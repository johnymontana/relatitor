//! The HTTPS server and trust anchor exist only in this process, on loopback.
use super::*;
use crate::settings::SettingsStore;
use rustls::{ServerConfig, ServerConnection, StreamOwned, pki_types::PrivatePkcs8KeyDer};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicUsize;
use std::thread;
use std::time::Instant;

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    RgbaImage::new(w, h)
        .write_to(&mut bytes, ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

#[test]
fn disabled_never_connects_enabled_loads_once_and_clear_removes_data() {
    let dir = tempfile::tempdir().unwrap();
    let db = StoreIdentity::new("test", None);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let url = format!("https://{address}/a.png?private=yes");
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
    let mut cache = ImageCache::new(dir.path());
    cache.test_root = Some(reqwest::Certificate::from_der(cert.der()).unwrap());
    let settings = SettingsStore::at(dir.path());
    let mut prefs = settings.load_database(&db).unwrap();
    assert!(!prefs.remote_images);
    assert!(cache.permission(&db, prefs.remote_images).is_none());
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    assert!(!dir.path().join("image-cache").exists());
    prefs.remote_images = true;
    settings.save_database(&db, &prefs);
    settings.flush().unwrap();
    drop(settings);
    let settings = SettingsStore::at(dir.path());
    assert!(settings.load_database(&db).unwrap().remote_images);
    assert!(
        !settings
            .load_database(&StoreIdentity::new("other", None))
            .unwrap()
            .remote_images
    );
    let config = Arc::new(
        ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                PrivatePkcs8KeyDer::from(signing_key.serialize_der()).into(),
            )
            .unwrap(),
    );
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    let worker = thread::spawn(move || {
        let start = Instant::now();
        while start.elapsed() < TIMEOUT {
            let Ok((stream, _)) = listener.accept() else {
                thread::sleep(Duration::from_millis(5));
                continue;
            };
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(TIMEOUT)).unwrap();
            let mut connection =
                StreamOwned::new(ServerConnection::new(config.clone()).unwrap(), stream);
            let mut buf = [0; 2048];
            let n = connection.read(&mut buf).unwrap();
            let request = std::str::from_utf8(&buf[..n]).unwrap();
            assert!(request.starts_with("GET /a.png?private=yes "));
            assert!(!request.to_lowercase().contains("referer:"));
            let before = seen.fetch_add(1, Ordering::SeqCst);
            let bytes = png(120, 50);
            write!(
                connection,
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            connection.write_all(&bytes).unwrap();
            connection.flush().unwrap();
            if before >= 1 {
                return;
            }
        }
    });
    let permission = cache.permission(&db, true).unwrap();
    assert_eq!(permission.load(&url, false).unwrap().width(), 96);
    assert_eq!(permission.load(&url, true).unwrap().width(), 120);
    assert_eq!(count.load(Ordering::SeqCst), 1);
    let folder = dir.path().join("image-cache");
    let files = || {
        std::fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>()
    };
    assert_eq!(files().len(), 1);
    assert!(!files()[0].to_string_lossy().contains("private"));
    cache.clear().unwrap();
    assert!(files().is_empty());
    assert!(permission.load(&url, false).is_none());
    let permission = cache.permission(&db, true).unwrap();
    assert_eq!(permission.load(&url, true).unwrap().width(), 120);
    worker.join().unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

#[test]
fn policy_falls_back_to_links_and_revokes_on_database_change() {
    for url in [
        "http://example.org/a.jpg",
        "https://foo:bar@example.org/a.png",
        "file:///example.png",
        "https://example.org/image.svg",
        "https://example.org/a.txt",
    ] {
        assert!(address(url).is_none());
    }
    assert_eq!(
        address("https://example.org/im.JPEG#x").unwrap().as_str(),
        "https://example.org/im.JPEG"
    );
    for address in [
        "127.0.0.1",
        "::1",
        "::ffff:192.168.1.42",
        "169.254.169.254",
        "fd00::1",
        "10.2.3.4",
        "100.64.0.4",
        "fe80::1",
        "192.0.2.1",
    ] {
        assert!(!public(address.parse().unwrap()), "{address}");
    }
    assert!(public("8.8.8.8".parse().unwrap()));
    let dir = tempfile::tempdir().unwrap();
    let cache = ImageCache::new(dir.path());
    let allowed = cache
        .permission(&StoreIdentity::new("a", None), true)
        .unwrap();
    assert!(
        cache
            .permission(&StoreIdentity::new("b", None), false)
            .is_none()
    );
    assert!(!allowed.current());
    assert!(decode(b"not an image", false).is_none());
    assert!(decode(&png(MAX_SIDE + 1, 1), true).is_none());
    assert!(decode(&vec![0; MAX_BYTES + 1], true).is_none());
}

#[test]
fn cache_is_bounded_and_ignores_unrelated_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut cache = disk::Cache::new(dir.path(), 5);
    let key = |c: char| format!("{}.rimg", c.to_string().repeat(64));
    cache.write(&key('a'), b"123").unwrap();
    cache.write(&key('b'), b"456").unwrap();
    assert!(cache.read(&key('a')).is_none());
    assert_eq!(cache.read(&key('b')).unwrap(), b"456");
    let unrelated = dir.path().join("image-cache/foreign.txt");
    std::fs::write(&unrelated, b"hi").unwrap();
    cache.clear().unwrap();
    assert_eq!(std::fs::read(unrelated).unwrap(), b"hi");
}
