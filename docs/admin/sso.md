---
title: 'Single sign-on with Authentik, Authelia, Keycloak'
description: 'Sign in to Mailmux with OpenID Connect: Authentik, Authelia, Keycloak, Google and other providers, step by step.'
---

# Single sign-on

People can sign in through Authentik, Keycloak, Authelia, Google or another OpenID Connect provider. `MAILMUX_PUBLIC_URL` must be set.

1. In Mailmux, open Administration → Single sign-on and copy the redirect URI.
2. At the provider, create a confidential web application (authorization code flow) with that redirect URI.
3. Back in Mailmux, enter the issuer address, client ID and client secret.
4. Each user links their account in Settings → Security, after typing their Mailmux password.

In the apps for Android, Linux and Windows people choose **Sign in with the browser** and find the provider there.

Mailmux never creates users this way and never matches them by e-mail address. Signing in through the provider skips Mailmux's own two-factor code, so turn on two-factor login there. The provider must be reachable over `https` with a certificate from a public authority.
