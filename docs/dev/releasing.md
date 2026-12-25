---
title: 'Releasing'
description: 'How a release of Mailmux is made: tag, images, apps and the Android signing key.'
---

# Releasing

A tag `v1.2.3` (or `v1.2.3-beta.1`) publishes everything: the container
images, the Android, Linux and Windows apps, checksums and a software bill of
materials. The tag must name the version in `Cargo.toml`; the apps take theirs
from the same place. Write what is new into `CHANGELOG.md` first, under
`## 1.2.3`: it opens the page of the release.

```bash
git tag v1.2.3 && git push origin v1.2.3
```

Or on the website: **Releases, Draft a new release**, type the new tag, **Publish**. The
page is empty at first; the workflow fills it after about half an hour.

## The Android signing key (once)

Android installs an update only when it is signed with the same key as the
app that is there. So a release needs one key that stays the same forever.
**If it is lost, nobody can update: everyone has to uninstall and start
again.** Keep a copy of the file and its password somewhere safe.

1. Make the key, on your own computer (`keytool` comes with Java):

   ```bash
   keytool -genkeypair -keystore mailmux-release.jks -alias mailmux -keyalg RSA -keysize 4096 -validity 20000 -dname "CN=Mailmux"
   ```

2. Turn it into text:

   ```bash
   base64 -w0 mailmux-release.jks > mailmux-release.txt
   ```

3. In the repository, under Settings, Secrets and variables, Actions, add two
   secrets:

   | Name | Value |
   | --- | --- |
   | `ANDROID_KEYSTORE_BASE64` | what is in `mailmux-release.txt` |
   | `ANDROID_KEYSTORE_PASSWORD` | the password you chose |

4. Delete `mailmux-release.txt`.

Without the secrets the workflow for a tag stops with a message. Builds for
pull requests use a throwaway key.
