const redirectEl = document.getElementById('redirect');
const layoutModelEl = document.getElementById('layoutModel');
const bridgeUrlEl = document.getElementById('bridgeUrl');
const bridgeUriEl = document.getElementById('bridgeUri');
const bridgeTokenEl = document.getElementById('bridgeToken');
const statusEl = document.getElementById('status');

chrome.storage.sync.get({ pdfRedirect: true, layoutModel: '', bridgeUrl: '', bridgeUri: '' }, (items) => {
  redirectEl.checked = Boolean(items.pdfRedirect);
  layoutModelEl.value = items.layoutModel || '';
  bridgeUrlEl.value = items.bridgeUrl || '';
  bridgeUriEl.value = items.bridgeUri || '';
});
chrome.storage.local.get({ bridgeToken: '' }, (items) => {
  bridgeTokenEl.value = items.bridgeToken || '';
});

document.getElementById('save').addEventListener('click', () => {
  chrome.storage.sync.set(
    {
      pdfRedirect: redirectEl.checked,
      layoutModel: layoutModelEl.value.trim(),
      bridgeUrl: bridgeUrlEl.value.trim(),
      bridgeUri: bridgeUriEl.value.trim(),
    },
    () => {
      chrome.storage.local.set({ bridgeToken: bridgeTokenEl.value.trim() }, () => {
        statusEl.textContent = '已保存';
        setTimeout(() => {
          statusEl.textContent = '';
        }, 1500);
      });
    },
  );
});
