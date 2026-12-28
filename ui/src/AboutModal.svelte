<script lang="ts">
  import {invoke, isTauri} from '@tauri-apps/api/core'
  import {ArrowUp, ArrowUpRight, X} from '@lucide/svelte'
  import briskhavenLogo from './assets/briskhaven-logo.png'
  import lovelyauthIcon from './assets/lovelyauth-icon.png'
  import agendabellMark from './assets/agendabell-mark.svg'

  let {
    open = false,
    onclose,
    version = '0.1.0',
  }: {
    open: boolean
    onclose: () => void
    version?: string
  } = $props()

  const desktop = isTauri()
  const isAppOrigin =
    typeof window !== 'undefined' &&
    (window.location.protocol === 'tauri:' ||
      window.location.hostname === 'tauri.localhost')

  function handleKeydown(event: KeyboardEvent) {
    if (open && event.key === 'Escape') {
      event.preventDefault()
      onclose()
    }
  }

  function handleBackdropClick(event: MouseEvent) {
    if (event.target === event.currentTarget) {
      onclose()
    }
  }

  async function openExternal(event: MouseEvent, url: string) {
    if (desktop && isAppOrigin) {
      event.preventDefault()
      try {
        await invoke('first_run', {action: 'open_url', options: {url}})
      } catch {
        window.open(url, '_blank', 'noopener,noreferrer')
      }
    }
  }

  const products = [
    {
      name: 'LovelyAuth',
      tagline: 'Your codes, close at hand.',
      description:
        'Connected 2FA verification code vault for the web, browser app, and terminal (lovelyauth CLI). Encrypted vault, passwordless sign-in, no ad tracking.',
      href: 'https://lovelyauth.com',
      cta: 'Visit lovelyauth.com',
      icon: lovelyauthIcon,
      iconBg: '#101414',
    },
    {
      name: 'Agenda Bell',
      tagline: 'Never miss a meeting again.',
      description:
        'Free calendar agenda and meeting alert app for macOS, Windows, iPhone, iPad, and Android that brings all your calendars into one clear view.',
      href: 'https://agendabell.com',
      cta: 'Visit agendabell.com',
      icon: agendabellMark,
      iconBg: '#eef2ff',
    },
  ] as const

  const studioLinks = [
    {label: 'GitterUp.com', href: 'https://gitterup.com'},
    {label: 'BriskhavenLabs.com', href: 'https://briskhavenlabs.com'},
    {label: 'GitHub', href: 'https://github.com/BriskhavenLabs/gitterup'},
  ] as const
</script>

<svelte:window onkeydown={handleKeydown} />

{#if open}
  <div
    class="backdrop"
    role="presentation"
    onclick={handleBackdropClick}
    data-about-modal
  >
    <div
      class="dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="about-gitterup-title"
    >
      <div class="banner">
        <div class="banner-glow-teal" aria-hidden="true"></div>
        <div class="banner-glow-emerald" aria-hidden="true"></div>

        <button
          type="button"
          class="close-btn"
          aria-label="Close About dialog"
          onclick={onclose}
        >
          <X size={18} />
        </button>

        <div class="banner-content">
          <div class="app-row">
            <span class="app-mark" aria-hidden="true">
              <ArrowUp strokeWidth={3.3} size={20} />
            </span>
            <h2 id="about-gitterup-title">GitterUp</h2>
            <span class="version-pill">v{version}</span>
          </div>

          <div class="studio-badge">
            <img
              src={briskhavenLogo}
              alt="Briskhaven Labs"
              width="24"
              height="24"
              class="studio-emblem"
            />
            <span>Maintained by <b>Briskhaven</b> <strong>Labs</strong></span>
          </div>

          <p class="studio-copy">
            Briskhaven Labs builds calm, dependable apps for developers and everyday work.
          </p>

          <div class="banner-links">
            {#each studioLinks as link (link.href)}
              <a
                href={link.href}
                target={desktop ? '_self' : '_blank'}
                rel="noopener noreferrer"
                class="banner-link"
                onclick={(e) => openExternal(e, link.href)}
              >
                {link.label}
                <ArrowUpRight size={14} />
              </a>
            {/each}
          </div>
        </div>
      </div>

      <div class="body">
        <div class="section-label">More from Briskhaven Labs</div>

        <div class="product-grid">
          {#each products as product (product.name)}
            <div class="product-card">
              <div class="product-top">
                <span
                  class="product-icon"
                  style:background={product.iconBg}
                  aria-hidden="true"
                >
                  <img src={product.icon} alt="" width="34" height="34" />
                </span>
                <div class="product-head">
                  <h3>{product.name}</h3>
                  <div class="product-tagline">{product.tagline}</div>
                </div>
              </div>
              <p class="product-desc">{product.description}</p>
              <a
                href={product.href}
                target={desktop ? '_self' : '_blank'}
                rel="noopener noreferrer"
                class="product-cta"
                onclick={(e) => openExternal(e, product.href)}
              >
                {product.cta}
                <ArrowUpRight size={14} />
              </a>
            </div>
          {/each}
        </div>

        <div class="modal-footer">
          <span class="copyright">© 2026 Briskhaven Labs LLC</span>
          <button type="button" class="done-btn" onclick={onclose}>Close</button>
        </div>
      </div>
    </div>
  </div>
{/if}

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 9000;
    display: grid;
    place-items: center;
    padding: 16px;
    background: rgba(4, 17, 30, 0.58);
    backdrop-filter: blur(5px);
  }
  .dialog {
    width: min(640px, 100%);
    max-height: calc(100vh - 32px);
    overflow-y: auto;
    border-radius: 20px;
    background: #f8f8f5;
    border: 1px solid #d5dcd4;
    box-shadow: 0 28px 80px rgba(4, 17, 30, 0.36);
    text-align: left;
  }
  .banner {
    position: relative;
    overflow: hidden;
    padding: 26px 26px 22px;
    background: linear-gradient(155deg, #071525 0%, #04111e 100%);
    border-bottom: 1px solid rgba(0, 200, 168, 0.25);
    color: #eef6f8;
  }
  .banner-glow-teal,
  .banner-glow-emerald {
    position: absolute;
    border-radius: 999px;
    pointer-events: none;
    filter: blur(48px);
  }
  .banner-glow-teal {
    width: 260px;
    height: 150px;
    top: -60px;
    right: -30px;
    background: rgba(0, 200, 168, 0.24);
  }
  .banner-glow-emerald {
    width: 220px;
    height: 140px;
    bottom: -70px;
    left: 20%;
    background: rgba(52, 211, 153, 0.16);
  }
  .close-btn {
    position: absolute;
    top: 16px;
    right: 16px;
    z-index: 2;
    display: grid;
    place-items: center;
    width: 34px;
    height: 34px;
    margin: 0;
    padding: 0;
    border-radius: 999px;
    border: 1px solid rgba(255, 255, 255, 0.14);
    background: rgba(255, 255, 255, 0.08);
    color: #dbe8ee;
    box-shadow: none;
  }
  .close-btn:hover {
    background: rgba(255, 255, 255, 0.18);
    color: #ffffff;
  }
  .banner-content {
    position: relative;
    z-index: 1;
    padding-right: 36px;
  }
  .app-row {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .app-mark {
    display: grid;
    place-items: center;
    width: 32px;
    height: 32px;
    border-radius: 10px;
    background: #fa5828;
    color: #ffffff;
    transform: rotate(-6deg);
  }
  .app-row h2 {
    margin: 0;
    font-size: 24px;
    font-weight: 850;
    letter-spacing: -0.04em;
    color: #ffffff;
  }
  .version-pill {
    font-size: 12px;
    font-weight: 700;
    padding: 3px 9px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.1);
    border: 1px solid rgba(255, 255, 255, 0.14);
    color: #cfe0e7;
  }
  .studio-badge {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    margin-top: 14px;
    padding: 6px 12px 6px 8px;
    border-radius: 999px;
    background: rgba(0, 200, 168, 0.1);
    border: 1px solid rgba(0, 200, 168, 0.28);
    font-size: 13px;
    color: #c5dbe4;
  }
  .studio-emblem {
    width: 22px;
    height: 22px;
    object-fit: contain;
  }
  .studio-badge b {
    color: #ffffff;
    font-weight: 750;
  }
  .studio-badge strong {
    color: #34d399;
    font-weight: 800;
  }
  .studio-copy {
    margin: 12px 0 0;
    font-size: 14.5px;
    line-height: 1.55;
    color: #b7ccd6;
  }
  .banner-links {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    margin-top: 16px;
  }
  .banner-link {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 6px 12px;
    border-radius: 10px;
    background: rgba(255, 255, 255, 0.08);
    border: 1px solid rgba(255, 255, 255, 0.15);
    color: #eef7fa;
    font-size: 13px;
    font-weight: 700;
    text-decoration: none;
    transition: background 150ms ease, border-color 150ms ease;
  }
  .banner-link:hover {
    background: rgba(0, 200, 168, 0.18);
    border-color: rgba(52, 211, 153, 0.45);
  }
  .body {
    padding: 22px 26px 22px;
  }
  .section-label {
    font-size: 12px;
    font-weight: 800;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: #55645d;
    margin-bottom: 12px;
  }
  .product-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 14px;
  }
  .product-card {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    padding: 16px;
    border-radius: 14px;
    background: #ffffff;
    border: 1px solid #dfe2da;
  }
  .product-top {
    display: flex;
    align-items: center;
    gap: 11px;
  }
  .product-icon {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: 12px;
    flex: none;
    overflow: hidden;
    border: 1px solid rgba(29, 40, 36, 0.08);
  }
  .product-icon img {
    width: 34px;
    height: 34px;
    object-fit: contain;
  }
  .product-head {
    min-width: 0;
  }
  .product-head h3 {
    margin: 0;
    font-size: 16px;
    font-weight: 800;
    color: #1d2824;
    line-height: 1.2;
  }
  .product-tagline {
    margin-top: 2px;
    font-size: 12.5px;
    font-weight: 650;
    color: #10794e;
  }
  .product-desc {
    margin: 12px 0 14px;
    font-size: 13.5px;
    line-height: 1.55;
    color: #4d5b54;
    flex: 1;
  }
  .product-cta {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 8px 12px;
    border-radius: 10px;
    background: #f2f4ef;
    border: 1px solid #cfd7d0;
    color: #183e35;
    font-size: 13px;
    font-weight: 750;
    text-decoration: none;
    width: fit-content;
    transition: background 150ms ease, border-color 150ms ease;
  }
  .product-cta:hover {
    background: #e5ede8;
    border-color: #19865e;
  }
  .modal-footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: 18px;
    padding-top: 14px;
    border-top: 1px solid #dfe2da;
  }
  .copyright {
    font-size: 12.5px;
    color: #5e6c64;
  }
  .done-btn {
    margin: 0;
    width: auto;
    padding: 7px 16px;
    border-radius: 10px;
    background: #1d2824;
    color: #ffffff;
    font-size: 13.5px;
    font-weight: 750;
    box-shadow: none;
  }
  .done-btn:hover {
    background: #2c3d37;
  }
  @media (max-width: 580px) {
    .product-grid {
      grid-template-columns: 1fr;
    }
    .banner {
      padding: 20px 18px 18px;
    }
    .body {
      padding: 18px;
    }
    .done-btn {
      width: auto;
    }
  }
</style>
