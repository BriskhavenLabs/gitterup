#!/usr/bin/env bash
# Run from the repository root with Docker. Build the manager, then restrict
# its test container to three processors. Return failure if resource checks
# hide a pause or admit a check on a small machine. No credential required.
set -euo pipefail
image=$(docker build --quiet .)
docker run --rm --network none --cpuset-cpus=0-2 --entrypoint sh "$image" -ec '
    export HOME=/tmp
    root=$(mktemp -d)
    GH_TOKEN=example-only gitterup --data "$root" --project example/one serve --desktop --port 0 >/dev/null 2>&1 &
    manager=$!
    trap "kill $manager" EXIT
    for i in $(seq 1 60); do
        test -s "$root/dashboard.url" && break
        sleep 0.2
    done
    gitterup --data "$root" machines drain local --timeout 0
    if gitterup --data "$root" run --live >"$root/message" 2>&1; then exit 1; fi
    grep "Resume this computer" "$root/message"
    gitterup --data "$root" machines resume local
    if gitterup --data "$root" run --live >"$root/message" 2>&1; then exit 1; fi
    grep "four processor cores" "$root/message"
'
