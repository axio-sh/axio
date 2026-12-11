#!/bin/sh
# Run from the host with bench mounted read-only and no network except loopback.
set -eu
bench=$(cd "$(dirname "$0")/.." && pwd)
image=$(docker image inspect --format '{{.Id}}' axio-harness-footprint:local)
source_commit=$(docker image inspect --format '{{index .Config.Labels "org.opencontainers.image.revision"}}' "$image")
if [ -z "$source_commit" ]; then
    echo "Rebuild the image with its Axio source revision label." >&2
    exit 1
fi
host_cpu=$(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m)
exec docker run --pull never --rm --network none --cap-drop ALL \
    --security-opt no-new-privileges --cpus 4 --memory 4g \
    --mount "type=bind,src=$bench,dst=/bench,readonly" \
    "$image" python3 /bench/harnesses/measure.py \
    --image-digest "$image" --axio-commit "$source_commit" --host-cpu "$host_cpu" "$@"
