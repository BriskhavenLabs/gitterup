#!/bin/sh
# Connect a personal account or one named organization and start its manager.
# Usage: sh compose-app.sh [organization]. Prints private setup and dashboard
# links to this terminal. Exits nonzero on build, setup or startup failure.
set -eu
cd "$(dirname "$0")"
export COMPOSE_FILE=compose.app.yaml
if [ "$#" -gt 1 ]; then
    echo "Use sh compose-app.sh or sh compose-app.sh organization" >&2
    exit 1
fi
if [ -n "$(docker compose ps --status running -q manager)" ]; then
    echo "The manager is running. Finish all checks and stop it before changing GitHub access." >&2
    exit 1
fi
if [ "$#" -eq 1 ]; then
    set -- --org "$1"
fi
docker compose build manager
docker compose run --rm -T --service-ports setup "$@"
docker compose up -d --no-build manager
# Wait for a successful authenticated response before printing the saved link.
for attempt in 1 2 3 4 5 6 7 8 9 10; do
    if docker compose exec -T manager gitterup --data /data status --live >/dev/null 2>&1; then
        echo "Open your private GitterUp dashboard on this computer"
        docker compose exec -T manager cat /data/dashboard.url
        exit 0
    fi
    sleep 1
done
echo "The dashboard did not start. Check docker compose -f compose.app.yaml logs manager." >&2
exit 1
