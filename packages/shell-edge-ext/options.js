const redirectEl = document.getElementById('redirect');
const statusEl = document.getElementById('status');

chrome.storage.sync.get({ pdfRedirect: true }, (items) => {
  redirectEl.checked = Boolean(items.pdfRedirect);
});

document.getElementById('save').addEventListener('click', () => {
  chrome.storage.sync.set({ pdfRedirect: redirectEl.checked }, () => {
    statusEl.textContent = '已保存';
    setTimeout(() => {
      statusEl.textContent = '';
    }, 1500);
  });
});
