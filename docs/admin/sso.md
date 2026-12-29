---
title: 'Single sign-on with Authentik, Authelia, Keycloak'
description: 'Sign in to Mailmux with OpenID Connect: Authentik step by step, and the settings for Authelia, Keycloak, Google and other providers.'
---

# Single sign-on

People can sign in through [Authentik](#authentik), Authelia, Keycloak, Google or
[another OpenID Connect provider](#other-providers).

**Good to know first**

- Mailmux never creates users this way, and never matches them by e-mail address. Everyone
  needs a [Mailmux user](./users) first and links it once. The password keeps working.
- Signing in through the provider skips Mailmux's own two-factor code, so turn on two-factor
  login at the provider.
- There can be one provider at a time.

**What it needs**

- `MAILMUX_PUBLIC_URL` is set to the address people open, see
  [Configuration](./configuration).
- The provider has an `https` address with a certificate from a public authority. Both the
  Mailmux server and people's browsers must reach it at that same address.

## Authentik

Say Mailmux is at `https://mail.example.org` and Authentik at `https://auth.example.org`.

### 1. Copy the redirect URI

In Mailmux, open **Administration → OAuth clients → Single sign-on** and copy the redirect
URI. It looks like this:

```
https://mail.example.org/api/v1/auth/sso/callback
```

### 2. Create the application in Authentik

Open Authentik's **Admin interface**, go to **Applications → Applications** and choose
**New Application**. Older versions call it **Create with Provider**. A wizard opens:

1. **Application**: the name `Mailmux` and the slug `mailmux`. The slug becomes part of the
   issuer address.
2. **Provider type**: **OAuth2/OpenID Connect**.
3. **Provider**:

   | Field | Value |
   | --- | --- |
   | Authorization flow | The implicit consent one signs people in without asking each time |
   | Client type | **Confidential** |
   | Client ID, Client Secret | Already filled in. Copy both |
   | Redirect URIs | **Strict**, and the address from step 1. If it asks for a kind, **Authorization** |
   | Signing Key | Any of the list, such as *authentik Self-signed Certificate* |
   | Encryption Key | **Leave it empty.** Mailmux cannot read encrypted tokens |

   Leave everything under *Advanced protocol settings* as it is.
4. **Bindings**: who may use it. With none, every Authentik user may sign in there. To limit
   it, bind a group. Either way, only people with a linked Mailmux user get in.
5. **Submit**.

### 3. Enter it in Mailmux

Back in **Administration → OAuth clients → Single sign-on**:

| Field | Value |
| --- | --- |
| Name on the button | `Authentik`, or whatever people know it as |
| Issuer address | `https://auth.example.org/application/o/mailmux/` |
| Client ID, Client secret | From step 2 |

`mailmux` in the issuer address is the slug. **Save** asks Authentik for its settings, so a
wrong address shows at once. It does not check the client ID and secret: the first sign-in
does.

### 4. Link your user

Each person does this once, in the browser: **Settings → your name → Link**, then type the
Mailmux password and sign in to Authentik.

From then on the sign-in page shows **Sign in with Authentik**. In the apps for Android,
Linux and Windows, choose **Sign in with the browser** and find the button there.

### If it does not work

| What you see | What to do |
| --- | --- |
| *The provider calls itself …* when saving | Copy the address from that message into the issuer field. If it is `http://`, or an internal name, your reverse proxy does not pass `Host` and `X-Forwarded-Proto` to Authentik |
| *404* when saving | The slug is wrong, or the application has no provider |
| Another error when saving | The Mailmux server cannot reach the address, or its certificate is not from a public authority. Try `curl https://auth.example.org/application/o/mailmux/.well-known/openid-configuration` there |
| Authentik shows *Redirect URI Error* | The redirect URI at Authentik differs from the one in Mailmux. Every character counts |
| *That account isn't linked to a Mailmux user yet* | Sign in with the password and do step 4 |
| *Single sign-on didn't work* | The client secret is wrong, an encryption key is set, or the clocks of the two servers differ. The [log of Mailmux](./troubleshooting) says which |

Do not change *Subject mode* of the provider later: Authentik then gives everybody a new
identity, and they have to link again.

## Other providers

The steps are the same everywhere:

1. Copy the redirect URI from **Administration → OAuth clients → Single sign-on**.
2. At the provider, create a **confidential** web client for the **authorization code** flow
   with that redirect URI, and the scopes `openid`, `email` and `profile`.
3. Enter the issuer address, client ID and client secret in Mailmux.
4. Everyone links their user in **Settings → your name**.

| Provider | Issuer address |
| --- | --- |
| Authelia | The address of Authelia, such as `https://auth.example.org` |
| Keycloak | `https://auth.example.org/realms/<realm>` |
| Google | `https://accounts.google.com` |

Others call it *issuer* or *OpenID configuration*. An address that ends in
`/.well-known/openid-configuration` works too.

## Turning it off

**Turn off** on the same page. Passwords keep working, and the links stay for when you set up
the same provider again.
