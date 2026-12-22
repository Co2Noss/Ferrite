(() => {
  // Interactive browser preview. Everything here uses sample data held in
  // page memory. It never reads or changes anything on the visitor's PC.
  const root = document.querySelector('[data-demo]');
  if (!root) return;

  const reduceMotion = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  const wait = (ms) => new Promise((resolve) => window.setTimeout(resolve, reduceMotion ? 10 : ms));
  const fmtMb = (mb) => (mb >= 1024 ? `${(mb / 1024).toFixed(2)} GB` : `${Math.round(mb)} MB`);
  const plural = (count, one, many) => `${count} ${count === 1 ? one : many}`;
  const OS_BASELINE_SECONDS = 4.7;

  // ---------------------------------------------------------------- Toasts
  const toastContainer = document.getElementById('toast-container');
  function showToast(message, tone = 'rust') {
    if (!toastContainer) return;
    const toast = document.createElement('div');
    toast.className = `toast toast--${tone}`;
    const dot = document.createElement('span');
    dot.className = 'toast-dot';
    dot.setAttribute('aria-hidden', 'true');
    const text = document.createElement('span');
    text.textContent = message;
    toast.append(dot, text);
    toastContainer.appendChild(toast);
    window.setTimeout(() => {
      toast.classList.add('is-leaving');
      window.setTimeout(() => toast.remove(), reduceMotion ? 10 : 260);
    }, 3200);
  }

  // ---------------------------------------------------------------- Tabs
  const tabs = Array.from(root.querySelectorAll('[data-demo-tab]'));
  const panels = Array.from(root.querySelectorAll('[data-demo-panel]'));
  const titleEl = root.querySelector('.preview-head [data-demo-title]');
  const subtitleEl = root.querySelector('.preview-head [data-demo-subtitle]');

  const activateTab = (name, moveFocus = false) => {
    let activeTab = null;
    tabs.forEach((tab) => {
      const active = tab.dataset.demoTab === name;
      tab.setAttribute('aria-selected', String(active));
      tab.tabIndex = active ? 0 : -1;
      tab.classList.toggle('is-active', active);
      if (active) activeTab = tab;
      if (active && moveFocus) tab.focus();
    });
    panels.forEach((panel) => {
      const active = panel.dataset.demoPanel === name;
      panel.classList.toggle('is-active', active);
      panel.hidden = !active;
    });
    if (activeTab) {
      if (titleEl) titleEl.textContent = activeTab.dataset.demoTitle || 'System dashboard';
      if (subtitleEl) subtitleEl.textContent = activeTab.dataset.demoSubtitle || '';
    }
  };

  tabs.forEach((tab, index) => {
    tab.addEventListener('click', () => activateTab(tab.dataset.demoTab));
    tab.addEventListener('keydown', (event) => {
      let next = null;
      if (event.key === 'ArrowDown' || event.key === 'ArrowRight') next = (index + 1) % tabs.length;
      else if (event.key === 'ArrowUp' || event.key === 'ArrowLeft') next = (index - 1 + tabs.length) % tabs.length;
      else if (event.key === 'Home') next = 0;
      else if (event.key === 'End') next = tabs.length - 1;
      if (next !== null) {
        event.preventDefault();
        activateTab(tabs[next].dataset.demoTab, true);
      }
    });
  });

  // ------------------------------------------------------------- Switches
  const switches = Array.from(root.querySelectorAll('[data-demo-switch]'));
  const initialSwitch = new Map();
  switches.forEach((button) => {
    initialSwitch.set(button, button.getAttribute('aria-checked') === 'true');
    button.addEventListener('click', () => {
      setSwitch(button, !isOn(button));
      renderAll();
    });
  });

  function isOn(button) {
    return button.getAttribute('aria-checked') === 'true';
  }

  function setSwitch(button, on) {
    button.setAttribute('aria-checked', String(on));
    const label = button.querySelector('.demo-switch-label');
    if (label) label.textContent = on ? 'On' : 'Off';
  }

  // -------------------------------------------------------------- Cleaner
  const cleanRows = Array.from(root.querySelectorAll('[data-demo-clean]')).map((row) => {
    const input = row.querySelector('.demo-check-input');
    return {
      row,
      input,
      sizeEl: row.querySelector('[data-demo-size]'),
      mb: Number(row.dataset.demoMb) || 0,
      selected: Boolean(input && input.checked),
      cleaned: false,
      initialSelected: Boolean(input && input.checked),
    };
  });

  const cleanTotalEl = root.querySelector('[data-demo-clean-total]');
  const cleanFreedEl = root.querySelector('[data-demo-freed]');
  const cleanScanBtn = root.querySelector('[data-demo-clean-scan]');
  const cleanRunBtn = root.querySelector('[data-demo-clean-run]');
  const cleanStatusEl = root.querySelector('[data-demo-clean-status]');
  const selectAllBtn = root.querySelector('[data-demo-select-all]');

  const setCleanStatus = (text) => {
    if (cleanStatusEl) cleanStatusEl.textContent = text;
  };

  const CLEAN_STATUS_INITIAL = cleanStatusEl ? cleanStatusEl.textContent : '';
  let scanned = false;
  let freedMb = 0;
  let cleanBusy = false;
  let cleanScanning = false;
  let cleanToken = 0;

  const cleanRemaining = () => cleanRows.filter((item) => !item.cleaned);
  const cleanSelected = () => cleanRows.filter((item) => !item.cleaned && item.selected);
  const cleanSelectedTotal = () => cleanSelected().reduce((sum, item) => sum + item.mb, 0);

  cleanRows.forEach((item) => {
    if (!item.input) return;
    item.input.addEventListener('change', () => {
      if (item.cleaned) {
        item.input.checked = false;
        return;
      }
      item.selected = item.input.checked;
      scanned = false;
      setCleanStatus('Selection changed. Run Scan preview again.');
      renderCleaner();
    });
  });

  selectAllBtn?.addEventListener('click', () => {
    if (cleanBusy) return;
    const remaining = cleanRemaining();
    const allSelected = remaining.length > 0 && remaining.every((item) => item.selected);
    remaining.forEach((item) => {
      item.selected = !allSelected;
    });
    scanned = false;
    setCleanStatus('Selection changed. Run Scan preview again.');
    renderAll();
  });

  cleanScanBtn?.addEventListener('click', async () => {
    if (cleanBusy) return;
    const token = ++cleanToken;
    cleanBusy = true;
    cleanScanning = true;
    cleanScanBtn.textContent = 'Scanning sample data\u2026';
    cleanScanBtn.setAttribute('aria-busy', 'true');
    if (cleanStatusEl) cleanStatusEl.textContent = 'Scanning sample data in your browser\u2026';
    renderCleaner();
    await wait(650);
    if (token !== cleanToken) return;
    cleanBusy = false;
    cleanScanning = false;
    scanned = true;
    cleanScanBtn.removeAttribute('aria-busy');
    const count = cleanSelected().length;
    if (cleanStatusEl) {
      cleanStatusEl.textContent = `Sample scan finished: ${plural(count, 'category', 'categories')}, ${fmtMb(
        cleanSelectedTotal(),
      )}. Nothing on your PC was read.`;
    }
    renderAll();
  });

  cleanRunBtn?.addEventListener('click', async () => {
    if (cleanBusy || !scanned) return;
    const items = cleanSelected();
    if (!items.length) return;
    const total = items.reduce((sum, item) => sum + item.mb, 0);
    const token = ++cleanToken;
    cleanBusy = true;
    cleanRunBtn.textContent = 'Cleaning sample data\u2026';
    cleanRunBtn.setAttribute('aria-busy', 'true');
    renderCleaner();
    await wait(600);
    if (token !== cleanToken) return;
    cleanBusy = false;
    scanned = false;
    freedMb += total;
    items.forEach((item) => {
      item.cleaned = true;
      item.selected = false;
    });
    cleanRunBtn.removeAttribute('aria-busy');
    if (cleanStatusEl) {
      cleanStatusEl.textContent = `Cleaned ${fmtMb(total)} of sample data. Your PC is unchanged.`;
    }
    renderAll();
  });

  function renderCleaner() {
    const remaining = cleanRemaining();
    const total = cleanSelectedTotal();
    cleanRows.forEach((item) => {
      if (item.input) {
        item.input.checked = item.selected && !item.cleaned;
        item.input.disabled = item.cleaned || cleanBusy;
      }
      item.row.classList.toggle('is-cleaned', item.cleaned);
      if (item.sizeEl) item.sizeEl.textContent = item.cleaned ? 'Cleaned' : fmtMb(item.mb);
    });
    if (cleanTotalEl) cleanTotalEl.textContent = fmtMb(total);
    if (cleanFreedEl) cleanFreedEl.textContent = fmtMb(freedMb);
    if (selectAllBtn) {
      const allSelected = remaining.length > 0 && remaining.every((item) => item.selected);
      selectAllBtn.textContent = allSelected ? 'Clear selection' : 'Select all';
      selectAllBtn.disabled = remaining.length === 0 || cleanBusy;
    }
    if (cleanScanBtn) {
      cleanScanBtn.disabled = cleanBusy || remaining.length === 0 || total === 0;
      if (!cleanScanning) cleanScanBtn.textContent = scanned ? 'Rescan preview' : 'Scan preview';
    }
    if (cleanRunBtn) {
      cleanRunBtn.disabled = cleanBusy || !scanned || total === 0;
      if (!cleanBusy) cleanRunBtn.textContent = 'Clean preview';
    }
  }

  // ------------------------------------------------------------- Security
  const securityRunBtn = root.querySelector('[data-demo-security-run]');
  const securityTimeEl = root.querySelector('[data-demo-security-time]');
  const securityStatusEl = root.querySelector('[data-demo-security-status]');
  const SECURITY_TIME_INITIAL = securityTimeEl ? securityTimeEl.textContent : '';
  const SECURITY_STATUS_INITIAL = securityStatusEl ? securityStatusEl.textContent : '';
  let securityBusy = false;
  let securityToken = 0;

  securityRunBtn?.addEventListener('click', async () => {
    if (securityBusy) return;
    const token = ++securityToken;
    securityBusy = true;
    securityRunBtn.disabled = true;
    securityRunBtn.textContent = 'Checking sample data\u2026';
    securityRunBtn.setAttribute('aria-busy', 'true');
    if (securityTimeEl) securityTimeEl.textContent = 'Checking\u2026';
    if (securityStatusEl) securityStatusEl.textContent = 'Checking sample security results in your browser\u2026';
    await wait(700);
    if (token !== securityToken) return;
    securityBusy = false;
    securityRunBtn.disabled = false;
    securityRunBtn.textContent = 'Run check preview';
    securityRunBtn.removeAttribute('aria-busy');
    if (securityTimeEl) securityTimeEl.textContent = 'Sample check refreshed just now.';
    if (securityStatusEl) {
      securityStatusEl.textContent = 'Sample check finished: 6 good, 1 to review. Nothing on your PC was read.';
    }
  });

  // -------------------------------------------------- Startup and network
  const startupSummaryEl = root.querySelector('[data-demo-startup-summary]');
  const networkSummaryEl = root.querySelector('[data-demo-network-summary]');
  const startupGroup = switches.filter((button) => button.dataset.demoSwitch === 'startup');
  const networkGroup = switches.filter((button) => button.dataset.demoSwitch === 'network');
  const baseStartupSeconds =
    OS_BASELINE_SECONDS +
    startupGroup.reduce(
      (sum, button) => sum + (button.dataset.demoDefault === 'on' ? Number(button.dataset.demoImpact) || 0 : 0),
      0,
    );

  function renderStartup() {
    if (!startupSummaryEl) return;
    const estimate = startupGroup.reduce(
      (sum, button) => sum + (isOn(button) ? Number(button.dataset.demoImpact) || 0 : 0),
      OS_BASELINE_SECONDS,
    );
    startupSummaryEl.textContent = `Estimated startup time: ${baseStartupSeconds.toFixed(1)}s \u2192 ${estimate.toFixed(
      1,
    )}s (sample).`;
  }

  function renderNetwork() {
    if (!networkSummaryEl) return;
    const onCount = networkGroup.filter(isOn).length;
    const changedCount = networkGroup.filter(
      (button) => isOn(button) !== (button.dataset.demoDefault === 'on'),
    ).length;
    networkSummaryEl.textContent =
      `${plural(onCount, 'network action', 'network actions')} on in this sample plan` +
      `${changedCount ? ` (${changedCount} changed from defaults)` : ''}.`;
  }

  // ----------------------------------------------------------- Overview bits
  const quickStatusEl = root.querySelector('[data-demo-quick-status]');
  root.querySelectorAll('[data-demo-quick]').forEach((button) => {
    button.addEventListener('click', () => {
      const cmd = button.dataset.demoQuick || 'the task';
      const label = button.dataset.demoQuickLabel || cmd;
      if (quickStatusEl) {
        quickStatusEl.textContent = `Preview only: Ferrite would run ${cmd} on your PC. Nothing ran here.`;
      }
      showToast(`Preview only: ${label} did not run.`, 'cyan');
    });
  });

  const sampleFreedEl = root.querySelector('[data-demo-sample-freed]');
  const sampleRecoverableEl = root.querySelector('[data-demo-sample-recoverable]');
  const cleanTempBtn = root.querySelector('[data-demo-clean-temp]');
  const cleanTempStatusEl = root.querySelector('[data-demo-clean-temp-status]');
  const clutterBar = root.querySelector('.clutter-bar');
  let sampleCleaned = false;

  function renderDiskSample() {
    if (sampleFreedEl) sampleFreedEl.textContent = sampleCleaned ? '5.51 GB' : '3.41 GB';
    if (sampleRecoverableEl) sampleRecoverableEl.textContent = sampleCleaned ? '0.0 GB' : '2.1 GB';
    if (clutterBar) clutterBar.classList.toggle('is-empty', sampleCleaned);
    if (cleanTempBtn) {
      cleanTempBtn.textContent = sampleCleaned ? 'Sample cleaned' : 'Clean sample files';
      cleanTempBtn.disabled = sampleCleaned;
    }
    if (cleanTempStatusEl) {
      cleanTempStatusEl.textContent = sampleCleaned
        ? 'Sample cleared. These numbers changed only in your browser.'
        : 'Sample numbers only. Nothing on your PC changes.';
    }
  }

  cleanTempBtn?.addEventListener('click', () => {
    if (sampleCleaned) return;
    sampleCleaned = true;
    renderDiskSample();
    showToast('Preview only: sample numbers changed. Nothing on your PC was touched.', 'green');
  });

  root.querySelector('[data-demo-elevate]')?.addEventListener('click', () => {
    showToast('Preview only: Windows would show a UAC prompt. Nothing changed here.', 'cyan');
  });

  function renderAll() {
    renderCleaner();
    renderStartup();
    renderNetwork();
    renderDiskSample();
  }

  // ---------------------------------------------------------------- Reset
  const resetBtn = root.querySelector('[data-demo-reset]');
  function resetDemo() {
    cleanToken += 1;
    securityToken += 1;
    cleanBusy = false;
    cleanScanning = false;
    securityBusy = false;
    scanned = false;
    freedMb = 0;
    sampleCleaned = false;
    cleanRows.forEach((item) => {
      item.selected = item.initialSelected;
      item.cleaned = false;
    });
    if (cleanScanBtn) {
      cleanScanBtn.textContent = 'Scan preview';
      cleanScanBtn.removeAttribute('aria-busy');
    }
    if (cleanRunBtn) {
      cleanRunBtn.textContent = 'Clean preview';
      cleanRunBtn.removeAttribute('aria-busy');
    }
    if (cleanStatusEl) cleanStatusEl.textContent = CLEAN_STATUS_INITIAL;
    if (securityRunBtn) {
      securityRunBtn.disabled = false;
      securityRunBtn.textContent = 'Run check preview';
      securityRunBtn.removeAttribute('aria-busy');
    }
    if (securityTimeEl) securityTimeEl.textContent = SECURITY_TIME_INITIAL;
    if (securityStatusEl) securityStatusEl.textContent = SECURITY_STATUS_INITIAL;
    if (quickStatusEl) {
      quickStatusEl.textContent =
        'Preview only. Pick a task to see the local command Ferrite would run. Nothing runs here.';
    }
    switches.forEach((button) => setSwitch(button, initialSwitch.get(button)));
    if (toastContainer) toastContainer.replaceChildren();
    activateTab('overview');
    renderAll();
  }
  resetBtn?.addEventListener('click', resetDemo);

  // The CSS shows the Overview panel as a static sample until this is set.
  root.dataset.demoReady = 'true';
  activateTab('overview');
  renderAll();
})();
