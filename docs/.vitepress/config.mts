import { defineConfig } from 'vitepress'

const base = '/mailmux/'
const repo = 'https://github.com/LucaCraft89/mailmux'

export default defineConfig({
  base,
  lang: 'en',
  title: 'Mailmux',
  description:
    'A self-hosted mail client: every mailbox in one inbox, with native apps for Android, Linux and Windows and a web app.',
  cleanUrls: true,
  lastUpdated: true,
  srcExclude: ['dev/plan.md'],
  ignoreDeadLinks: [/^http:\/\/localhost/],
  sitemap: { hostname: 'https://lucacraft89.github.io/mailmux/' },
  head: [
    ['link', { rel: 'icon', type: 'image/svg+xml', href: `${base}logo.svg` }],
    ['meta', { name: 'theme-color', content: '#006c0c' }],
    ['meta', { property: 'og:image', content: 'https://lucacraft89.github.io/mailmux/banner.png' }],
    ['meta', { property: 'og:title', content: 'Mailmux' }],
    // A colour the reader picked, before the page is drawn.
    ['script', {}, `try{const c=localStorage.getItem('mailmux-colors');if(c){const s=document.createElement('style');s.id='md-picked';s.textContent=c;document.head.append(s)}}catch{}`],
  ],
  vite: { ssr: { noExternal: ['@material/material-color-utilities'] } },
  markdown: { theme: { light: 'github-light', dark: 'github-dark' }, image: { lazyLoading: true } },
  themeConfig: {
    logo: '/logo.svg',
    search: { provider: 'local' },
    outline: [2, 3],
    socialLinks: [{ icon: 'github', link: repo }],
    editLink: { pattern: `${repo}/edit/main/docs/:path`, text: 'Improve this page' },
    footer: { message: 'Free software under the AGPL 3.0.', copyright: 'Mailmux reads mail, it is not a mail server.' },
    nav: [
      { text: 'Install', link: '/install/', activeMatch: '/install/' },
      { text: 'Admin guide', link: '/admin/', activeMatch: '/admin/' },
      { text: 'Accounts', link: '/accounts/', activeMatch: '/accounts/' },
      { text: 'Apps', link: '/apps/', activeMatch: '/apps/' },
      { text: 'Using it', link: '/guide/', activeMatch: '/guide/' },
      { text: 'Download', link: `${repo}/releases` },
    ],
    sidebar: [
      {
        text: 'Install',
        collapsed: false,
        items: [
          { text: 'Choose a way', link: '/install/' },
          { text: 'Docker', link: '/install/docker' },
          { text: 'Proxmox container', link: '/install/proxmox' },
          { text: 'Without Docker', link: '/install/native' },
          { text: 'Ports', link: '/install/ports' },
          { text: 'Updating', link: '/install/updating' },
          { text: 'Extras', link: '/install/extras' },
        ],
      },
      {
        text: 'Reverse proxy',
        collapsed: false,
        items: [
          { text: 'What it needs', link: '/install/proxy' },
          { text: 'NPM and NPMplus', link: '/install/npm' },
          { text: 'Cloudflare Tunnel', link: '/install/cloudflare' },
          { text: 'Caddy, Traefik, nginx', link: '/install/other-proxies' },
        ],
      },
      {
        text: 'Admin guide',
        collapsed: false,
        items: [
          { text: 'First steps', link: '/admin/' },
          { text: 'Configuration', link: '/admin/configuration' },
          { text: 'Users', link: '/admin/users' },
          { text: 'Single sign-on', link: '/admin/sso' },
          { text: 'Backups', link: '/admin/backups' },
          { text: 'AI features', link: '/admin/ai' },
          { text: 'Security', link: '/admin/security' },
          { text: 'Health and disk space', link: '/admin/monitoring' },
          { text: 'Troubleshooting', link: '/admin/troubleshooting' },
        ],
      },
      {
        text: 'Mail accounts',
        collapsed: false,
        items: [
          { text: 'Overview', link: '/accounts/' },
          { text: 'Gmail', link: '/accounts/gmail' },
          { text: 'Outlook, Microsoft 365', link: '/accounts/outlook' },
          { text: 'IMAP and POP3', link: '/accounts/imap' },
          { text: 'Fastmail, Stalwart (JMAP)', link: '/accounts/jmap' },
          { text: 'Proton Mail', link: '/accounts/proton' },
        ],
      },
      {
        text: 'Apps',
        collapsed: false,
        items: [
          { text: 'Overview', link: '/apps/' },
          { text: 'Android', link: '/apps/android' },
          { text: 'Notifications with ntfy', link: '/apps/ntfy' },
          { text: 'Linux', link: '/apps/linux' },
          { text: 'Windows', link: '/apps/windows' },
          { text: 'Web and iPhone', link: '/apps/web' },
        ],
      },
      {
        text: 'Using Mailmux',
        collapsed: false,
        items: [
          { text: 'The inbox', link: '/guide/' },
          { text: 'Writing and sending', link: '/guide/writing' },
          { text: 'Search', link: '/guide/search' },
          { text: 'Rules, labels, order', link: '/guide/organise' },
          { text: 'Calendar and contacts', link: '/guide/calendar' },
          { text: 'AI and assistants', link: '/guide/ai' },
          { text: 'Safety and privacy', link: '/guide/safety' },
          { text: 'Looks and layout', link: '/guide/looks' },
        ],
      },
      {
        text: 'Development',
        collapsed: true,
        items: [
          { text: 'How it is built', link: '/dev/' },
          { text: 'API', link: '/dev/api' },
          { text: 'Releasing', link: '/dev/releasing' },
          { text: 'Roadmap', link: '/dev/roadmap' },
        ],
      },
    ],
  },
})
