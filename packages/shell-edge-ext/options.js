const redirectEl = document.getElementById('redirect');
const layoutModelEl = document.getElementById('layoutModel');
const statusEl = document.getElementById('status');

chrome.storage.sync.get({ pdfRedirect: true, layoutModel: '' }, (items) => {
  redirectEl.checked = Boolean(items.pdfRedirect);
  layoutModelEl.value = items.layoutModel || '';
});

document.getElementById('save').addEventListener('click', () => {
  chrome.storage.sync.set({ pdfRedirect: redirectEl.checked, layoutModel: layoutModelEl.value.trim() }, () => {
    statusEl.textContent = '已保存';
    setTimeout(() => {
      statusEl.textContent = '';
    }, 1500);
  });
});
