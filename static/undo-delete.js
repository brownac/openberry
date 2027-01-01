(() => {
  const DELAY_MS = 5000;
  let pending = null;

  function i18n(key, fallback) {
    try {
      const catalog = window.__OPENBERRY_I18N__ || {};
      const messages = catalog.messages || {};
      const fb = catalog.fallback || {};
      const pick = (entry) => {
        if (typeof entry === 'string' && entry) return entry;
        if (Array.isArray(entry) && typeof entry[0] === 'string' && entry[0]) return entry[0];
        return '';
      };
      return pick(messages[key]) || pick(fb[key]) || fallback || key;
    } catch (_) {
      return fallback || key;
    }
  }

  function escapeHtml(value) {
    return String(value)
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;');
  }

  function ensureBar() {
    let bar = document.getElementById('undo-delete-bar');
    if (bar) return bar;
    bar = document.createElement('div');
    bar.id = 'undo-delete-bar';
    bar.className = 'undo-delete-bar';
    bar.hidden = true;
    bar.setAttribute('role', 'status');
    bar.setAttribute('aria-live', 'polite');
    bar.setAttribute('aria-atomic', 'true');
    bar.innerHTML =
      '<span class="undo-delete-message"></span>' +
      '<button type="button" class="btn btn-ghost btn-small undo-delete-btn"></button>';
    bar.querySelector('.undo-delete-btn').textContent = i18n('ui.undo', 'Undo');
    document.body.appendChild(bar);
    bar.querySelector('.undo-delete-btn').addEventListener('click', () => {
      if (pending) cancelPending(pending, true);
    });
    return bar;
  }

  function showBar(message) {
    const bar = ensureBar();
    bar.querySelector('.undo-delete-message').textContent = message;
    bar.hidden = false;
    bar.classList.add('is-visible');
    // Don't steal focus; the status message is announced via aria-live.
  }

  function hideBar() {
    const bar = document.getElementById('undo-delete-bar');
    if (!bar) return;
    bar.hidden = true;
    bar.classList.remove('is-visible');
  }

  function rowForForm(form) {
    return form.closest('.recent-item, .log-row, [data-log-row]');
  }

  function setPendingVisual(form, isPending) {
    const row = rowForForm(form);
    const targets = row ? [row] : [form];
    targets.forEach((el) => {
      el.classList.toggle('is-delete-pending', isPending);
      if (isPending) {
        el.setAttribute('aria-busy', 'true');
      } else {
        el.removeAttribute('aria-busy');
      }
    });
    // Disable other action controls in the row while pending to prevent conflicting actions.
    if (row) {
      row.querySelectorAll('button, a[href], input, select, textarea').forEach((el) => {
        if (el.closest('#undo-delete-bar')) return;
        if (isPending) {
          if (el.hasAttribute('disabled')) {
            el.dataset.undoWasDisabled = 'true';
          } else {
            el.dataset.undoDisabledBy = 'true';
            el.setAttribute('disabled', 'true');
            if (el.tagName === 'A') {
              el.dataset.undoHref = el.getAttribute('href') || '';
              el.removeAttribute('href');
              el.setAttribute('aria-disabled', 'true');
            }
          }
        } else if (el.dataset.undoDisabledBy === 'true') {
          el.removeAttribute('disabled');
          delete el.dataset.undoDisabledBy;
          if (el.tagName === 'A') {
            if (el.dataset.undoHref) el.setAttribute('href', el.dataset.undoHref);
            delete el.dataset.undoHref;
            el.removeAttribute('aria-disabled');
          }
        }
      });
    }
  }

  function commitPending(entry) {
    if (!entry || pending !== entry) return;
    pending = null;
    hideBar();
    const form = entry.form;
    if (!form || !form.isConnected) return;
    form.dataset.undoCommitted = 'true';
    // Re-enable controls so form submit includes what it needs and htmx can process.
    setPendingVisual(form, false);
    try {
      if (typeof form.requestSubmit === 'function') {
        form.requestSubmit();
      } else {
        form.submit();
      }
    } catch (_) {
      // Last resort: plain submit.
      form.submit();
    }
  }

  function cancelPending(entry, announce) {
    if (!entry) return;
    if (pending === entry) {
      window.clearTimeout(entry.timer);
      pending = null;
    }
    setPendingVisual(entry.form, false);
    hideBar();
    const cancelledMessage = i18n('ui.delete_cancelled', 'Delete cancelled.');
    if (announce && typeof window.hbToast === 'function') {
      window.hbToast(cancelledMessage);
    } else if (announce) {
      const bar = ensureBar();
      bar.querySelector('.undo-delete-message').textContent = cancelledMessage;
      bar.hidden = false;
      bar.classList.add('is-visible');
      window.setTimeout(hideBar, 1800);
    }
  }

  function scheduleDelete(form) {
    if (pending && pending.form === form) {
      return;
    }
    if (pending && pending.form !== form) {
      // Commit previous pending delete immediately to avoid confusing multiple-undone state.
      commitPending(pending);
    }
    const entry = { form: form, timer: 0 };
    pending = entry;
    setPendingVisual(form, true);
    showBar(i18n('ui.log_will_be_deleted_in_5_seconds', 'Log will be deleted in 5 seconds.'));
    entry.timer = window.setTimeout(() => {
      commitPending(entry);
    }, DELAY_MS);
  }

  document.addEventListener('submit', (event) => {
    const form = event.target;
    if (!(form instanceof HTMLFormElement)) return;
    if (!form.matches('[data-delete-log-form]')) return;
    if (form.dataset.undoCommitted === 'true') {
      delete form.dataset.undoCommitted;
      return;
    }
    event.preventDefault();
    event.stopImmediatePropagation();
    scheduleDelete(form);
  }, true);

  // If htmx triggers confirm logic in some versions, do not interfere; we removed hx-confirm.
  // Commit pending delete before page navigation started by link clicks? No - navigation
  // naturally cancels the timer and the delete never happens, which is safer.
})();
