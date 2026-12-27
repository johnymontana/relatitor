chrome.devtools.panels.create("Relatitor","relate-app-icon-16.png","extension/panel.html",panel => {
  let visible;
  panel.onShown.addListener(win => {
    visible = win;
    win.activate?.();
  });
  panel.onHidden.addListener(() => {
    visible?.suspend?.();
    visible = undefined;
  });
});
