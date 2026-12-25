<script setup lang="ts">
import { withBase } from 'vitepress'
import { ref } from 'vue'

const releases = 'https://github.com/LucaCraft89/mailmux/releases'

const ways = [
  {
    name: 'Docker',
    link: '/install/docker',
    text: 'A script asks a few questions. HTTPS and a Cloudflare Tunnel are optional answers.',
    code: 'git clone https://github.com/LucaCraft89/mailmux\ncd mailmux && deploy/setup.sh',
  },
  {
    name: 'Proxmox',
    link: '/install/proxmox',
    text: 'Run this in the shell of your node. It makes a small container and installs everything.',
    code: 'bash -c "$(curl -fsSL https://raw.githubusercontent.com/LucaCraft89/mailmux/main/deploy/proxmox.sh)"',
  },
  {
    name: 'Debian, Ubuntu',
    link: '/install/native',
    text: 'No Docker: PostgreSQL and Mailmux as system services.',
    code: 'curl -fsSLO https://raw.githubusercontent.com/LucaCraft89/mailmux/main/deploy/install.sh\nsudo bash install.sh https://mail.example.org',
  },
]
const way = ref(0)
const copied = ref(false)
async function copy() {
  await navigator.clipboard.writeText(ways[way.value].code)
  copied.value = true
  setTimeout(() => (copied.value = false), 1500)
}

const more = [
  ['Search like in Gmail', 'from:, has:attachment, older_than: and the words inside PDF and Office files. Scans too, if you like.', '/guide/search'],
  ['Rules that work while you sleep', 'A rule is a search and what to do. Bring your filters from Gmail and Thunderbird.', '/guide/organise'],
  ['Sees through fakes', 'Checks who really sent a message and where links lead, and tells you why it worries.', '/guide/safety'],
  ['Events find your calendar', 'Invitations, tickets and “dinner at 8?” go to Nextcloud, iCloud or Google Calendar.', '/guide/calendar'],
  ['AI on your terms', 'Summaries, drafts and answers from a model on your own server, from a company you pick, or not at all.', '/guide/ai'],
  ['A wall between users', 'Family, friends or a team on one server. The database itself keeps them apart.', '/admin/security'],
]

const apps = [
  ['Android', 'APK, notifications without Google', '/apps/android'],
  ['Linux', 'AppImage and .deb, x86-64 and ARM', '/apps/linux'],
  ['Windows', 'Windows 10 and 11', '/apps/windows'],
  ['Web', 'Any browser, iPhone and iPad', '/apps/web'],
]
</script>

<template>
  <div class="landing">
    <section class="hero">
      <div class="words">
        <h1>Every mailbox.<br />One inbox.<br />Your server.</h1>
        <p>
          Mailmux is a self-hosted mail client. It collects Gmail, Outlook, iCloud, Proton and any IMAP account on a machine you own, and shows them in
          fast, native apps.
        </p>
        <div class="actions">
          <a class="button filled" :href="withBase('/install/')">Install it</a>
          <a class="button tonal" :href="releases">Get the apps</a>
        </div>
        <p class="note">Free software. In beta.</p>
      </div>
      <div class="picture">
        <img class="wide only-light" :src="withBase('/shots/desktop-light.webp')" alt="Mailmux on a computer: the unified inbox and an open conversation" />
        <img class="wide only-dark" :src="withBase('/shots/desktop-dark.webp')" alt="Mailmux on a computer: the unified inbox and an open conversation" />
        <img class="tall only-light" :src="withBase('/shots/phone-inbox.webp')" alt="Mailmux on a phone" />
        <img class="tall only-dark" :src="withBase('/shots/phone-inbox-dark.webp')" alt="Mailmux on a phone" />
      </div>
    </section>

    <section class="pair">
      <div class="card primary">
        <h2>Nothing moves house</h2>
        <p>
          Your mail stays where it is. Mailmux reads it, keeps a copy and carries every change back. No MX record, no
          port 25, no fixed address, and leaving takes one click.
        </p>
        <a :href="withBase('/accounts/')">Which accounts work</a>
      </div>
      <div class="card inverse">
        <h2>Apps, not web pages</h2>
        <p>
          Lists, buttons and menus are drawn by the app itself, in Material 3 and any colour you like. The web engine
          only gets to draw the inside of a formatted mail, with scripts off.
        </p>
        <a :href="withBase('/apps/')">See the apps</a>
      </div>
    </section>

    <section class="install">
      <h2>Up and running in minutes</h2>
      <div class="ways" role="tablist" aria-label="Ways to install">
        <button v-for="(w, i) in ways" :key="w.name" role="tab" :aria-selected="i === way" @click="way = i">
          {{ w.name }}
        </button>
      </div>
      <div class="terminal">
        <p>{{ ways[way].text }}</p>
        <pre><code>{{ ways[way].code }}</code></pre>
        <div class="actions">
          <button class="button tonal" @click="copy">{{ copied ? 'Copied' : 'Copy' }}</button>
          <a class="button text" :href="withBase(ways[way].link)">Read the guide</a>
        </div>
      </div>
      <p class="proxies">
        Guides for <a :href="withBase('/install/npm')">NPM and NPMplus</a>,
        <a :href="withBase('/install/cloudflare')">Cloudflare Tunnel</a>,
        <a :href="withBase('/install/other-proxies')">Caddy, Traefik, nginx</a> and
        <a :href="withBase('/install/ports')">which ports to open</a>.
      </p>
    </section>

    <section>
      <h2>What it does for you</h2>
      <div class="grid">
        <a v-for="[title, text, link] in more" :key="title" class="card plain" :href="withBase(link)">
          <h3>{{ title }}</h3>
          <p>{{ text }}</p>
        </a>
      </div>
    </section>

    <section class="pair">
      <div class="card primary">
        <h2>Gmail stops collecting</h2>
        <p>
          “Check mail from other accounts” ends in January 2027. What you can do about it, with Mailmux and without.
        </p>
        <a :href="withBase('/accounts/gmail-other-accounts')">Your options</a>
      </div>
      <div class="card inverse">
        <h2>Is it for you?</h2>
        <p>How it compares with Gmail, Roundcube and Thunderbird, where it runs and what it costs.</p>
        <a :href="withBase('/guide/questions')">Questions and answers</a>
      </div>
    </section>

    <section>
      <h2>On everything you use</h2>
      <div class="apps">
        <a v-for="[name, text, link] in apps" :key="name" :href="withBase(link)">
          <strong>{{ name }}</strong><span>{{ text }}</span>
        </a>
      </div>
    </section>
  </div>
</template>

<style scoped>
.landing {
  max-width: 1200px;
  margin: 0 auto;
  padding: 24px 24px 96px;
  color: var(--md-on-surface);
}
section + section {
  margin-top: 96px;
}
h1 {
  font-size: clamp(40px, 6vw, 68px);
  font-weight: 600;
  line-height: 1.06;
  letter-spacing: -0.03em;
  text-wrap: balance;
}
h2 {
  font-size: clamp(28px, 3.4vw, 40px);
  font-weight: 500;
  line-height: 1.15;
  letter-spacing: -0.015em;
  text-wrap: balance;
}
.hero {
  display: grid;
  grid-template-columns: minmax(0, 5fr) minmax(0, 7fr);
  align-items: center;
  gap: 48px;
  padding: 56px 0 56px 56px;
  border-radius: 48px;
  background: var(--md-primary-container);
  color: var(--md-on-primary-container);
  overflow: hidden;
}
.words p {
  margin-top: 20px;
  max-width: 34em;
  font-size: 18px;
  line-height: 28px;
}
.words .note {
  margin-top: 16px;
  font-size: 14px;
  line-height: 20px;
}
.actions {
  display: flex;
  flex-wrap: wrap;
  gap: 12px;
  margin-top: 28px;
}
.button {
  display: inline-flex;
  align-items: center;
  min-height: 48px;
  padding: 0 24px;
  border-radius: 24px;
  font-weight: 600;
  transition: border-radius 0.25s var(--md-easing), filter 0.2s;
}
.button:hover {
  filter: brightness(1.08);
}
.button:active {
  border-radius: 14px;
}
.filled {
  background: var(--md-on-primary-container);
  color: var(--md-primary-container);
}
.tonal {
  background: var(--md-secondary-container);
  color: var(--md-on-tonal);
}
.text {
  color: var(--md-primary);
}
.picture {
  position: relative;
  padding: 0 0 56px 64px;
}
.picture img {
  border-radius: 20px;
  box-shadow: 0 8px 28px rgb(0 0 0 / 0.28);
}
.wide {
  width: 118%;
  max-width: none;
}
.tall {
  position: absolute;
  left: 0;
  bottom: 0;
  width: 25%;
}
.pair {
  display: grid;
  grid-template-columns: 3fr 2fr;
  gap: 16px;
}
.card {
  display: block;
  padding: 32px;
  border-radius: 28px;
}
.card p {
  margin: 12px 0 20px;
  line-height: 26px;
  text-wrap: pretty;
}
.pair .card a {
  font-weight: 600;
  text-decoration: underline;
  text-underline-offset: 4px;
}
.primary {
  background: var(--md-secondary-container);
  color: var(--md-on-tonal);
}
.inverse {
  background: var(--md-inverse-surface);
  color: var(--md-inverse-on-surface);
}
.ways {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  margin: 24px 0 12px;
}
.ways button {
  min-height: 48px;
  padding: 0 22px;
  border-radius: 12px;
  background: var(--md-surface-container-high);
  color: var(--md-on-surface-variant);
  font-weight: 600;
  transition: border-radius 0.3s var(--md-easing), background 0.2s;
}
.ways button:first-child {
  border-radius: 24px 12px 12px 24px;
}
.ways button:last-child {
  border-radius: 12px 24px 24px 12px;
}
.ways button[aria-selected='true'] {
  border-radius: 24px;
  background: var(--md-primary);
  color: var(--md-on-primary);
}
.terminal {
  padding: 28px 32px;
  border-radius: 28px;
  background: var(--md-surface-container);
}
.terminal pre {
  margin-top: 16px;
  overflow-x: auto;
  font-family: var(--vp-font-family-mono);
  font-size: 15px;
  line-height: 26px;
}
.terminal .actions {
  margin-top: 16px;
}
.proxies {
  margin-top: 16px;
  color: var(--md-on-surface-variant);
}
.proxies a {
  color: var(--md-primary);
  font-weight: 500;
}
.grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(320px, 100%), 1fr));
  gap: 16px;
  margin-top: 28px;
}
.plain {
  padding: 24px 28px;
  background: var(--md-surface-container-low);
  transition: background 0.2s, border-radius 0.3s var(--md-easing);
}
.plain:hover {
  border-radius: 16px;
  background: var(--md-surface-container-high);
}
.plain h3 {
  font-size: 20px;
  font-weight: 600;
  line-height: 28px;
}
.plain p {
  margin: 6px 0 0;
  color: var(--md-on-surface-variant);
}
.apps {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(240px, 100%), 1fr));
  margin-top: 20px;
  border-top: 1px solid var(--md-outline-variant);
}
.apps a {
  padding: 20px 16px 20px 0;
}
.apps a:hover strong {
  color: var(--md-primary);
}
.apps strong {
  display: block;
  font-size: 22px;
  font-weight: 600;
  line-height: 30px;
}
.apps span {
  color: var(--md-on-surface-variant);
}
.dark .hero {
  background: color-mix(in srgb, var(--md-primary-container) 30%, var(--md-surface));
  color: var(--md-on-surface);
}
.dark .filled {
  background: var(--md-primary);
  color: var(--md-on-primary);
}
@media (max-width: 900px) {
  .landing {
    padding: 12px 16px 64px;
  }
  section + section {
    margin-top: 64px;
  }
  .hero {
    grid-template-columns: minmax(0, 1fr);
    gap: 36px;
    padding: 36px 0 36px 24px;
    border-radius: 32px;
  }
  .words {
    padding-right: 24px;
  }
  .picture {
    padding: 0 0 32px 48px;
  }
  .pair {
    grid-template-columns: minmax(0, 1fr);
  }
  .card,
  .terminal {
    padding: 24px;
  }
}
</style>
