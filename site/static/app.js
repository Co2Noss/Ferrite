(() => {
  const doc = document.documentElement;

  // Theme toggle. The head script applies a stored choice before first paint.
  const STORAGE_KEY = 'ferrite-theme';
  const lightMedia = window.matchMedia ? window.matchMedia('(prefers-color-scheme: light)') : null;
  const storedTheme = () => {
    try {
      const value = localStorage.getItem(STORAGE_KEY);
      return value === 'light' || value === 'dark' ? value : null;
    } catch {
      return null;
    }
  };
  const effectiveTheme = () => doc.dataset.theme || storedTheme() || (lightMedia && lightMedia.matches ? 'light' : 'dark');

  const updateThemeButtons = () => {
    const next = effectiveTheme() === 'dark' ? 'light' : 'dark';
    document.querySelectorAll('.theme-toggle').forEach((button) => {
      const label = `Switch to ${next} theme`;
      button.setAttribute('aria-label', label);
      button.setAttribute('title', label);
    });
  };
  updateThemeButtons();

  document.querySelectorAll('.theme-toggle').forEach((button) => {
    button.addEventListener('click', () => {
      const next = effectiveTheme() === 'dark' ? 'light' : 'dark';
      doc.dataset.theme = next;
      try {
        localStorage.setItem(STORAGE_KEY, next);
      } catch {
        // The theme still applies for this page view.
      }
      updateThemeButtons();
    });
  });
  if (lightMedia && lightMedia.addEventListener) {
    lightMedia.addEventListener('change', updateThemeButtons);
  }

  // Mobile navigation.
  const navToggle = document.querySelector('.nav-toggle');
  const nav = document.getElementById('site-nav');
  const closeNav = () => {
    if (!nav || !navToggle) return;
    nav.classList.remove('is-open');
    navToggle.setAttribute('aria-expanded', 'false');
  };
  if (nav && navToggle) {
    navToggle.addEventListener('click', () => {
      const open = nav.classList.toggle('is-open');
      navToggle.setAttribute('aria-expanded', String(open));
    });
    nav.querySelectorAll('a').forEach((link) => link.addEventListener('click', closeNav));
    document.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') closeNav();
    });
    window.addEventListener('resize', () => {
      if (window.innerWidth > 960) closeNav();
    });
  }

  // Header shadow after scrolling.
  const header = document.querySelector('.site-header');
  if (header) {
    const updateHeader = () => header.classList.toggle('is-scrolled', window.scrollY > 8);
    updateHeader();
    window.addEventListener('scroll', updateHeader, { passive: true });
  }

  // Lightweight reveal on scroll, skipped when the user prefers reduced motion.
  const reduceMotion = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  const revealItems = Array.from(document.querySelectorAll('.reveal'));
  if (!reduceMotion && 'IntersectionObserver' in window && revealItems.length) {
    revealItems.forEach((item) => item.classList.add('reveal-pending'));
    const observer = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry) => {
          if (!entry.isIntersecting) return;
          entry.target.classList.add('is-visible');
          observer.unobserve(entry.target);
        });
      },
      { rootMargin: '0px 0px -6% 0px', threshold: 0.05 },
    );
    revealItems.forEach((item) => observer.observe(item));
    // Failsafe: never leave content hidden if the observer never fires.
    window.setTimeout(() => revealItems.forEach((item) => item.classList.add('is-visible')), 2500);
  }

  // Lightbox for screenshots and GIFs.
  const dialog = document.getElementById('lightbox');
  const gallery = Array.from(document.querySelectorAll('[data-gallery]'));
  if (dialog && typeof dialog.showModal === 'function' && gallery.length) {
    const image = dialog.querySelector('#lightbox-img');
    const titleEl = dialog.querySelector('#lightbox-title');
    const captionEl = dialog.querySelector('#lightbox-caption');
    const countEl = dialog.querySelector('#lightbox-count');
    const prevButton = dialog.querySelector('[data-prev]');
    const nextButton = dialog.querySelector('[data-next]');
    let index = 0;
    let lastTrigger = null;

    const show = (nextIndex) => {
      index = (nextIndex + gallery.length) % gallery.length;
      const item = gallery[index];
      const title = item.dataset.title || '';
      const caption = item.dataset.caption || '';
      const kind = item.dataset.kind || 'PNG';
      image.src = item.dataset.full || '';
      image.alt = caption ? `${title} — ${caption}` : `${title} — Ferrite ${kind === 'GIF' ? 'demo' : 'screenshot'}`;
      titleEl.textContent = title;
      captionEl.textContent = caption;
      countEl.textContent = `${index + 1} / ${gallery.length}`;
      const multiple = gallery.length > 1;
      prevButton.hidden = !multiple;
      nextButton.hidden = !multiple;
    };

    const close = () => {
      if (dialog.open) dialog.close();
    };

    gallery.forEach((item, itemIndex) => {
      item.addEventListener('click', () => {
        lastTrigger = item;
        show(itemIndex);
        dialog.showModal();
        document.body.classList.add('lightbox-open');
      });
    });

    dialog.querySelectorAll('[data-close]').forEach((button) => button.addEventListener('click', close));
    prevButton.addEventListener('click', () => show(index - 1));
    nextButton.addEventListener('click', () => show(index + 1));
    dialog.addEventListener('click', (event) => {
      if (event.target === dialog || event.target.classList.contains('lightbox-panel')) close();
    });
    dialog.addEventListener('keydown', (event) => {
      if (event.key === 'ArrowLeft') {
        event.preventDefault();
        show(index - 1);
      } else if (event.key === 'ArrowRight') {
        event.preventDefault();
        show(index + 1);
      }
    });
    dialog.addEventListener('close', () => {
      document.body.classList.remove('lightbox-open');
      image.removeAttribute('src');
      if (lastTrigger) lastTrigger.focus();
    });
  }

  // Copy buttons for code blocks.
  document.querySelectorAll('[data-copy]').forEach((button) => {
    button.addEventListener('click', async () => {
      const target = document.querySelector(button.dataset.copy);
      if (!target) return;
      const text = target.textContent || '';
      const label = button.querySelector('.copy-label') || button;
      let copied = false;
      try {
        await navigator.clipboard.writeText(text);
        copied = true;
      } catch {
        copied = false;
      }
      if (!copied) {
        try {
          const area = document.createElement('textarea');
          area.value = text;
          area.setAttribute('readonly', '');
          area.style.position = 'fixed';
          area.style.opacity = '0';
          document.body.appendChild(area);
          area.select();
          copied = document.execCommand('copy');
          area.remove();
        } catch {
          copied = false;
        }
      }
      label.textContent = copied ? 'Copied' : 'Press Ctrl+C';
      button.classList.toggle('is-copied', copied);
      window.setTimeout(() => {
        label.textContent = 'Copy';
        button.classList.remove('is-copied');
      }, 1800);
    });
  });
})();
