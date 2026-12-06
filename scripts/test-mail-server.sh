#!/bin/zsh
# Local IMAP/SMTP test servers in Docker for pm-sync's integration tests and for live runs with
# sample mail. Nothing here talks to a real mail provider.
#
#   scripts/test-mail-server.sh start   # GreenMail: IMAP 127.0.0.1:3143, SMTP 3025, REST API 8080
#                                       # Dovecot 2.4: IMAP 127.0.0.1:3144 (CONDSTORE, QRESYNC, MOVE),
#                                       #   ManageSieve 127.0.0.1:4190
#   scripts/test-mail-server.sh stop
#
# GreenMail has none of CONDSTORE/QRESYNC, so it covers the plain-UID sync path; Dovecot covers the
# extensions. Dovecot accepts any user with the password "app-password-1" (scripts/test-dovecot/).
#
# Then: cargo test -p pm-sync --test greenmail -- --ignored --test-threads 1
#       cargo test -p pm-rules --test dovecot -- --ignored --test-threads 1
set -euo pipefail
cd "${0:A:h}/.."

NAME=penmail-greenmail
IMAGE=greenmail/standalone:2.1.5
DOVECOT=penmail-dovecot
DOVECOT_IMAGE=dovecot/dovecot:2.4.5

case "${1:-start}" in
  start)
    docker rm -f "$NAME" "$DOVECOT" >/dev/null 2>&1 || true
    docker run -d --name "$NAME" \
      -e GREENMAIL_OPTS='-Dgreenmail.setup.test.all -Dgreenmail.hostname=0.0.0.0 -Dgreenmail.users.login=email' \
      -p 127.0.0.1:3025:3025 -p 127.0.0.1:3143:3143 -p 127.0.0.1:8080:8080 \
      "$IMAGE" >/dev/null
    docker run -d --name "$DOVECOT" -p 127.0.0.1:3144:31143 -p 127.0.0.1:4190:34190 \
      -v "$PWD/scripts/test-dovecot/local.conf:/etc/dovecot/conf.d/zz-penmail.conf:ro" \
      "$DOVECOT_IMAGE" >/dev/null
    for _ in {1..60}; do
      if curl -fsS http://127.0.0.1:8080/api/service/readiness >/dev/null 2>&1 \
        && (printf 'a LOGOUT\r\n'; sleep 0.2) | nc -w 2 127.0.0.1 3144 2>/dev/null | grep -q Dovecot; then
        echo "GreenMail and Dovecot ready"
        exit 0
      fi
      sleep 0.5
    done
    echo "test servers didn't start" >&2
    docker logs "$NAME" >&2
    docker logs "$DOVECOT" >&2
    exit 1
    ;;
  stop)
    docker rm -f "$NAME" "$DOVECOT" >/dev/null
    ;;
  *)
    echo "usage: $0 start|stop" >&2
    exit 2
    ;;
esac
