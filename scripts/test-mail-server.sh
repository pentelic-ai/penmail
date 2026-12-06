#!/bin/zsh
# A local GreenMail (IMAP/SMTP test server) in Docker for pm-sync's integration tests and for
# screenshots with sample mail. Nothing here talks to a real mail provider.
#
#   scripts/test-mail-server.sh start   # IMAP 127.0.0.1:3143, SMTP 3025, REST API 8080
#   scripts/test-mail-server.sh stop
#
# Then: cargo test -p pm-sync --test greenmail -- --ignored --test-threads 1
set -euo pipefail

NAME=penmail-greenmail
IMAGE=greenmail/standalone:2.1.5

case "${1:-start}" in
  start)
    docker rm -f "$NAME" >/dev/null 2>&1 || true
    docker run -d --name "$NAME" \
      -e GREENMAIL_OPTS='-Dgreenmail.setup.test.all -Dgreenmail.hostname=0.0.0.0 -Dgreenmail.users.login=email' \
      -p 127.0.0.1:3025:3025 -p 127.0.0.1:3143:3143 -p 127.0.0.1:8080:8080 \
      "$IMAGE" >/dev/null
    for _ in {1..60}; do
      curl -fsS http://127.0.0.1:8080/api/service/readiness >/dev/null 2>&1 && { echo "GreenMail ready"; exit 0; }
      sleep 0.5
    done
    echo "GreenMail didn't start" >&2
    docker logs "$NAME" >&2
    exit 1
    ;;
  stop)
    docker rm -f "$NAME" >/dev/null
    ;;
  *)
    echo "usage: $0 start|stop" >&2
    exit 2
    ;;
esac
