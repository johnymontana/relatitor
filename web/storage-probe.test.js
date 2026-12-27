// Measure occupancy in the fresh, synthetic profile without logging names or values.
export async function storage(page) {
  return page.evaluate(async () => ({
    local:localStorage.length,session:sessionStorage.length,cookie:document.cookie.length,
    indexed:(await indexedDB.databases()).length,caches:(await caches.keys()).length,
    files:(await Array.fromAsync((await navigator.storage.getDirectory()).keys())).length,
  }));
}
