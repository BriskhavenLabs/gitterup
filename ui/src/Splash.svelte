<script lang="ts">
  import {onMount} from 'svelte'
  import {ArrowUp} from '@lucide/svelte'
  import briskhavenLogo from './assets/briskhaven-logo.png'

  const STORAGE_KEY = 'gitterup.splash.seen'

  let visible = $state(false)
  let fading = $state(false)

  let holdTimer: number | undefined
  let unmountTimer: number | undefined

  function dismiss() {
    if (!visible || fading) return
    window.clearTimeout(holdTimer)
    fading = true
    unmountTimer = window.setTimeout(() => {
      visible = false
    }, 350)
  }

  function handleKeydown(event: KeyboardEvent) {
    if (visible && event.key === 'Escape') {
      dismiss()
    }
  }

  onMount(() => {
    try {
      if (sessionStorage.getItem(STORAGE_KEY) === '1') return
      sessionStorage.setItem(STORAGE_KEY, '1')
    } catch {
      // Proceed even if storage is restricted in the current webview.
    }

    const reduced =
      typeof window !== 'undefined' &&
      window.matchMedia?.('(prefers-reduced-motion: reduce)').matches

    visible = true
    holdTimer = window.setTimeout(
      () => {
        fading = true
        unmountTimer = window.setTimeout(
          () => {
            visible = false
          },
          reduced ? 180 : 350,
        )
      },
      reduced ? 650 : 1400,
    )

    return () => {
      window.clearTimeout(holdTimer)
      window.clearTimeout(unmountTimer)
    }
  })
</script>

<svelte:window onkeydown={handleKeydown} />

{#if visible}
  <div
    class={['splash', {fading}]}
    role="presentation"
    onclick={dismiss}
    data-splash
  >
    <div class="aurora-teal" aria-hidden="true"></div>
    <div class="aurora-emerald" aria-hidden="true"></div>
    <div class="aurora-warm" aria-hidden="true"></div>

    <div class="splash-card">
      <div class="gitterup-row">
        <span class="splash-mark" aria-hidden="true">
          <ArrowUp strokeWidth={3.3} size={26} />
        </span>
        <span class="splash-title">GitterUp</span>
      </div>

      <div class="divider" aria-hidden="true"></div>

      <div class="studio-block">
        <span class="maintained-label">Maintained by</span>
        <div class="studio-row">
          <img
            src={briskhavenLogo}
            alt="Briskhaven Labs"
            class="studio-logo"
            width="30"
            height="30"
          />
          <span class="studio-name">Briskhaven <b>Labs</b></span>
        </div>
      </div>
    </div>
  </div>
{/if}

<style>
  .splash {
    position: fixed;
    inset: 0;
    z-index: 9999;
    display: grid;
    place-items: center;
    padding: 24px;
    background: radial-gradient(circle at 50% 35%, #07182a 0%, #04111e 72%);
    overflow: hidden;
    cursor: pointer;
    opacity: 1;
    transition: opacity 350ms ease;
  }
  .splash.fading {
    opacity: 0;
    pointer-events: none;
  }
  .aurora-teal,
  .aurora-emerald,
  .aurora-warm {
    position: absolute;
    border-radius: 999px;
    pointer-events: none;
    filter: blur(72px);
  }
  .aurora-teal {
    width: 440px;
    height: 260px;
    top: -60px;
    left: 50%;
    transform: translateX(-62%);
    background: rgba(0, 200, 168, 0.22);
  }
  .aurora-emerald {
    width: 420px;
    height: 260px;
    bottom: -70px;
    left: 50%;
    transform: translateX(-35%);
    background: rgba(52, 211, 153, 0.17);
  }
  .aurora-warm {
    width: 240px;
    height: 180px;
    top: 32%;
    left: 50%;
    transform: translateX(-50%);
    background: rgba(250, 88, 40, 0.11);
  }
  .splash-card {
    position: relative;
    z-index: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    padding: 36px 44px;
    border-radius: 24px;
    background: rgba(7, 21, 37, 0.68);
    border: 1px solid rgba(0, 200, 168, 0.22);
    box-shadow: 0 24px 70px rgba(0, 0, 0, 0.45);
    backdrop-filter: blur(14px);
    animation: splashRise 460ms cubic-bezier(0.22, 1, 0.36, 1) both;
  }
  .gitterup-row {
    display: inline-flex;
    align-items: center;
    gap: 13px;
  }
  .splash-mark {
    display: grid;
    place-items: center;
    width: 42px;
    height: 42px;
    border-radius: 13px;
    background: linear-gradient(135deg, #ff6b3d 0%, #fa5828 100%);
    color: #ffffff;
    transform: rotate(-6deg);
    box-shadow: 0 10px 24px rgba(250, 88, 40, 0.35);
  }
  .splash-title {
    font-size: 32px;
    font-weight: 850;
    letter-spacing: -0.04em;
    color: #f8fafc;
  }
  .divider {
    width: 68px;
    height: 1px;
    margin: 22px 0 18px;
    background: linear-gradient(
      90deg,
      transparent 0%,
      rgba(52, 211, 153, 0.55) 50%,
      transparent 100%
    );
  }
  .studio-block {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    animation: studioFade 520ms cubic-bezier(0.22, 1, 0.36, 1) 180ms both;
  }
  .maintained-label {
    font-size: 11px;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.16em;
    color: #8ca8b8;
  }
  .studio-row {
    display: inline-flex;
    align-items: center;
    gap: 9px;
  }
  .studio-logo {
    width: 30px;
    height: 30px;
    object-fit: contain;
    filter: drop-shadow(0 2px 10px rgba(52, 211, 153, 0.28));
  }
  .studio-name {
    font-size: 18px;
    font-weight: 700;
    letter-spacing: -0.02em;
    color: #e6f2f6;
  }
  .studio-name b {
    color: #34d399;
    font-weight: 800;
  }
  @keyframes splashRise {
    from {
      opacity: 0;
      transform: translateY(10px) scale(0.985);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }
  @keyframes studioFade {
    from {
      opacity: 0;
      transform: translateY(6px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .splash {
      transition: opacity 180ms ease;
    }
    .splash-card,
    .studio-block {
      animation: none;
    }
  }
  @media (max-width: 480px) {
    .splash-card {
      padding: 28px 28px;
      width: 100%;
      max-width: 320px;
    }
    .splash-title {
      font-size: 28px;
    }
  }
</style>
