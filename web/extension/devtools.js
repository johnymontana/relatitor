chrome.devtools.panels.create("Relatitor","","extension/panel.html",panel => {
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
