const VIEWER_PATH = 'viewer.html';
const REDIRECT_RULE_ID = 1;

async function readRedirectEnabled() {
  return new Promise((resolve) => {
    chrome.storage.sync.get({ pdfRedirect: true }, (items) => resolve(Boolean(items.pdfRedirect)));
  });
}

async function syncPdfRedirectRule() {
  const enabled = await readRedirectEnabled();
  const viewerUrl = chrome.runtime.getURL(VIEWER_PATH);
  try {
    if (!enabled) {
      await chrome.declarativeNetRequest.updateDynamicRules({ removeRuleIds: [REDIRECT_RULE_ID] });
      return;
    }
    await chrome.declarativeNetRequest.updateDynamicRules({
      removeRuleIds: [REDIRECT_RULE_ID],
      addRules: [
        {
          id: REDIRECT_RULE_ID,
          priority: 1,
          action: {
            type: 'redirect',
            redirect: {
              regexSubstitution: `${viewerUrl}?src=\\0`,
            },
          },
          condition: {
            regexFilter: '^https?://.*\\.pdf(\\?.*)?$',
            resourceTypes: ['main_frame'],
          },
        },
      ],
    });
  } catch (err) {
    console.warn('PdfDecomp: failed to update PDF redirect rule', err);
  }
}

chrome.runtime.onInstalled.addListener(() => {
  void syncPdfRedirectRule();
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: 'pdfdecomp-open-link',
      title: 'Open PDF with PdfDecomp',
      contexts: ['link'],
      targetUrlPatterns: ['*://*/*.pdf', '*://*/*.pdf?*'],
    });
  });
});

chrome.runtime.onStartup.addListener(() => {
  void syncPdfRedirectRule();
});

chrome.storage.onChanged.addListener((changes, area) => {
  if (area === 'sync' && changes.pdfRedirect) {
    void syncPdfRedirectRule();
  }
});

chrome.action.onClicked.addListener(() => {
  void chrome.tabs.create({ url: chrome.runtime.getURL(VIEWER_PATH) });
});

chrome.contextMenus.onClicked.addListener((info) => {
  if (info.menuItemId === 'pdfdecomp-open-link' && info.linkUrl) {
    const url = `${chrome.runtime.getURL(VIEWER_PATH)}?src=${encodeURIComponent(info.linkUrl)}`;
    void chrome.tabs.create({ url });
  }
});
