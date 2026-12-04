#!/bin/bash
# Daily backup of the histoloc database, for cron (hourly, so that a day on which the server was off
# at night is caught up with as soon as it is on again):
#
#   17 * * * * $HOME/histoloc/scripts/backup.sh
#
# Writes $BACKUP_DIR/histoloc-YYYY-MM-DD.dump once a day from 3 o'clock on and keeps the last
# $KEEP. The mirrors of the repositories are left out: they can be cloned again.
#
# A copy elsewhere, because a broken disk takes the backup with it: when rclone knows a remote
# called "histoloc-backup" (or $BACKUP_REMOTE, like drive:folder), the dump is sent there as well and
# the last $REMOTE_KEEP are kept. A failed upload is tried again the next hour. The settings with
# the passwords are never sent.
#
#   scripts/backup.sh now       back up at once, also when today's is there
#   scripts/backup.sh status    what there is, and how the last run ended
#
# Restore: see "Backup" in README.md
set -uo pipefail
umask 077
export DOCKER_HOST="${DOCKER_HOST:-unix:///var/run/docker.sock}"
REPO=$(cd "$(dirname "$0")/.." && pwd)
DIR=${BACKUP_DIR:-$HOME/histoloc-backup}
KEEP=${KEEP:-7}
MIN_FREE_GB=${MIN_FREE_GB:-15}
REMOTE=${BACKUP_REMOTE:-histoloc-backup:histoloc}
REMOTE_KEEP=${REMOTE_KEEP:-5}
BWLIMIT=${BWLIMIT:-400k} # bytes per second; the website answers over the same line
RCLONE=$(command -v rclone || echo "$HOME/bin/rclone")
DB=${DB_CONTAINER:-histoloc-postgres-1}

mkdir -p "$DIR" && chmod 700 "$DIR" || exit 1
log() { echo "$(date '+%F %T') $*" | tee -a "$DIR/backup.log"; }
fail() { log "FAILED: $*"; rm -f "$tmp"; exit 1; }
has_remote() { [ -x "$RCLONE" ] && "$RCLONE" listremotes 2>/dev/null | grep -qx "${REMOTE%%:*}:"; }
send() {
  has_remote && [ ! -e "$sent" ] || return 0
  local s=$SECONDS name; name=$(basename "$out")
  # rclone compares the checksums after the upload
  "$RCLONE" copyto --bwlimit "$BWLIMIT" --retries 3 "$out" "$REMOTE/$name" 2> "$DIR/.err" || { log "WARNING: not sent to $REMOTE: $(tail -1 "$DIR/.err")"; return 1; }
  touch "$sent"
  "$RCLONE" lsf "$REMOTE" --include 'histoloc-????-??-??.dump' | sort -r | tail -n +$((REMOTE_KEEP + 1)) | while read -r f; do
    "$RCLONE" deletefile "$REMOTE/$f" 2>> "$DIR/.err" || log "WARNING: $f could not be removed from $REMOTE"
  done
  log "SENT $name to $REMOTE, $((SECONDS - s)) s"
}
out=$DIR/histoloc-$(date +%F).dump
tmp=$out.part
sent=$out.sent

case "${1:-}" in
  status) ls -lh "$DIR"; tail -5 "$DIR/backup.log"; exit ;;
  now) ;;
  "") [ "$(date +%-H)" -ge 3 ] || exit 0 ;;
  *) echo "usage: $0 [now|status]"; exit 2 ;;
esac
exec 9> "$DIR/.lock"; flock -n 9 || { [ -z "${1:-}" ] || echo "a backup is running"; exit 0; }
if [ -z "${1:-}" ] && [ -e "$out" ]; then # today's is there; perhaps it still has to be sent
  send
  exit
fi
rm -f "$DIR"/*.part # of a run that was cut off

free=$(df -BG --output=avail "$DIR" | tail -1 | tr -dc 0-9)
[ "$free" -ge "$MIN_FREE_GB" ] || fail "only $free GB free, need $MIN_FREE_GB"

start=$SECONDS
# all from one moment, also while the scanner writes
docker exec "$DB" pg_dump -U histoloc -Fc -Z zstd:3 histoloc > "$tmp" 2> "$DIR/.err" || fail "pg_dump: $(tail -1 "$DIR/.err")"
# readable to its end, with every table in it
docker exec -i "$DB" pg_restore -f /dev/null < "$tmp" 2> "$DIR/.err" || fail "the dump cannot be read: $(tail -1 "$DIR/.err")"
want=$(docker exec "$DB" psql -U histoloc -Atc "SELECT count(*) FROM pg_class WHERE relkind = 'r' AND relnamespace = 'public'::regnamespace") || fail "cannot count the tables"
have=$(docker exec -i "$DB" pg_restore -l < "$tmp" | grep -c ' TABLE DATA public ')
[ "$have" = "$want" ] || fail "$have of $want tables in the dump"
mv "$tmp" "$out"
rm -f "$sent"
# what else is needed to start again; holds passwords, so it stays in this directory
tar -C "$REPO" -czf "$DIR/config.tar.gz" $(cd "$REPO" && ls .env docker-compose.override.yml 2>/dev/null) || log "WARNING: the settings were not saved"

ls -1 "$DIR"/histoloc-????-??-??.dump | sort -r | tail -n +$((KEEP + 1)) | while read -r f; do rm -f "$f" "$f.sent"; done
log "OK $(basename "$out"): $(du -h "$out" | cut -f1), $want tables, $((SECONDS - start)) s, $(ls "$DIR"/histoloc-*.dump | wc -l) kept"
send
