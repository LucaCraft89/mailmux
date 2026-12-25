---
title: 'Caddy, Traefik, nginx and HAProxy'
description: 'Ready reverse proxy configurations for Mailmux: Caddy, Traefik, nginx and HAProxy.'
---

# Caddy, Traefik, nginx, HAProxy

Replace `mail.example.org` with your name. `127.0.0.1:8080` is right when the
proxy runs on the same machine; otherwise see
[which address to use](./npm#_1-can-the-proxy-reach-mailmux).

## Caddy

```text
mail.example.org {
    reverse_proxy 127.0.0.1:8080
}
```

That is all: Caddy gets the certificate and does not hold answers back.

## Traefik

Put this next to Mailmux's `docker-compose.yml` as `docker-compose.override.yml`;
Docker reads it by itself. `traefik` is the network your Traefik uses,
`letsencrypt` its certificate resolver:

```yaml
services:
  mailmux:
    networks: [default, traefik]
    labels:
      traefik.enable: "true"
      traefik.docker.network: traefik
      traefik.http.routers.mailmux.rule: Host(`mail.example.org`)
      traefik.http.routers.mailmux.entrypoints: websecure
      traefik.http.routers.mailmux.tls.certresolver: letsencrypt
      traefik.http.services.mailmux.loadbalancer.server.port: "8080"

networks:
  traefik:
    external: true
```

Traefik must not sit behind a sign-in middleware for this router.

## nginx

```nginx
server {
    listen 443 ssl;
    http2 on;
    server_name mail.example.org;

    ssl_certificate     /etc/letsencrypt/live/mail.example.org/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/mail.example.org/privkey.pem;

    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_buffering off;
        proxy_read_timeout 300s;
    }
}

server {
    listen 80;
    server_name mail.example.org;
    return 301 https://$host$request_uri;
}
```

## HAProxy

```text
frontend https
    bind :443 ssl crt /etc/haproxy/certs/
    acl mailmux hdr(host) -i mail.example.org
    use_backend mailmux if mailmux

backend mailmux
    option forwardfor
    timeout server 300s
    server mailmux 127.0.0.1:8080 check
```

## Apache

Needs `a2enmod proxy proxy_http headers ssl`.

```apache
<VirtualHost *:443>
    ServerName mail.example.org
    SSLEngine on
    SSLCertificateFile    /etc/letsencrypt/live/mail.example.org/fullchain.pem
    SSLCertificateKeyFile /etc/letsencrypt/live/mail.example.org/privkey.pem

    ProxyPreserveHost On
    ProxyPass        / http://127.0.0.1:8080/ flushpackets=on timeout=300
    ProxyPassReverse / http://127.0.0.1:8080/
</VirtualHost>
```

## Tailscale

For yourself and your devices only, without a domain:

```bash
sudo tailscale serve --bg 8080
```

Mailmux is then at `https://machine.your-tailnet.ts.net`; use that as
`MAILMUX_PUBLIC_URL`.
