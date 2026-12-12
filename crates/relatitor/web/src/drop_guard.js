// Keeps a file dropped on the page from navigating it (issue #181).
//
// The app's native drop handler (graph/host.rs) takes every drag over the web view
// before WebKit sees it and opens what was dropped. This is a second guard, in case a
// drag ever reaches the page: the page has nothing that takes a drop, so it refuses
// every one.
export function installDropGuard(target) {
  const refuse = (e) => e.preventDefault()
  target.addEventListener('dragover', refuse)
  target.addEventListener('drop', refuse)
}
