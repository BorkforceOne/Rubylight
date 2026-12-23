# rubylight.de as a container: builds the site, then keeps only the finished files and a web server.
# Built from the repository's root, best with deploy/build.sh. README.md explains how it goes online.

FROM node:26.15.1-trixie-slim@sha256:a74d637856659a6f5bb7e8e815a0c9c0be1901711ae0d0279c1e8a53e8d0c27e AS build
# So that deploy/build.sh can remove what this stage leaves behind.
LABEL stage=rubylight-www-build
ENV ASTRO_TELEMETRY_DISABLED=1 CI=1
WORKDIR /repo/www
COPY www/package.json www/package-lock.json www/.npmrc ./
RUN npm ci --ignore-scripts --no-audit --no-fund

# The site shows the repository's own documents, and shares the console's colours and font.
COPY . /repo
# Who runs the site, for the legal notice. SITE_RELEASE=1 stops the build when something is missing there, or when a
# version in the release notes has no date.
ARG SITE_RELEASE=1 SITE_OWNER_NAME SITE_OWNER_STREET SITE_OWNER_CITY SITE_OWNER_COUNTRY SITE_OWNER_MAIL SITE_OWNER_PHONE SITE_OWNER_CONTACT SITE_OWNER_TAX
RUN mkdir /server && npm run build && node tools/verify.mjs dist && node tools/pack.mjs dist /server

FROM alpine:3.25.1@sha256:deacde40308b959536d03736c06b3d40e090189155a25fe244ec5c606cf9dc2e
LABEL org.opencontainers.image.source=https://github.com/RamazanKara/Rubylight \
      org.opencontainers.image.title="rubylight.de" \
      org.opencontainers.image.licenses=GPL-3.0-only
# With the newest fixes, also for what the base image brings along.
RUN apk upgrade --no-cache && apk add --no-cache nginx nginx-mod-http-brotli nginx-mod-http-js
COPY www/deploy/nginx.conf www/deploy/refresh.js www/deploy/releases.js www/deploy/start.sh /etc/site/
COPY --from=build /server/policy.conf /etc/site/
COPY --from=build /repo/www/dist /srv
USER 10001:10001
EXPOSE 8080
STOPSIGNAL SIGQUIT
HEALTHCHECK --interval=30s --timeout=3s --start-period=10s --start-interval=1s CMD wget -qO /dev/null http://127.0.0.1:8080/health
CMD ["/etc/site/start.sh"]
