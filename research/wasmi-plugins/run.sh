#!/bin/sh
# Reproduce the standalone measurements in README.md, one process per scenario.
#
# Needs stable Rust with the wasm32-unknown-unknown target, and network access
# for the two iptv-org playlists (fetched once into target/fixtures). Prints
# Markdown tables; `./run.sh | tee results/<platform>.md` keeps them.
#
# The in-situ measurement (`plugin-host insitu`, a live VuIO) is not run from
# here: it cannot keep SSDP off the LAN. See README.md.
set -eu
cd "$(dirname "$0")"

variants=target/variants
fixtures=target/fixtures
mkdir -p "$variants" "$fixtures"

for list in countries/il index; do
    file="$fixtures/$(basename "$list").m3u"
    [ -s "$file" ] || curl -fsSL --max-time 60 -o "$file" "https://iptv-org.github.io/iptv/$list.m3u"
done

plugin() { # <name> <rustflags> [cargo args...]
    name=$1 flags=$2
    shift 2
    RUSTFLAGS="$flags" cargo build -q -p m3u-refresh --release --target wasm32-unknown-unknown "$@"
    cp target/wasm32-unknown-unknown/release/m3u_refresh.wasm "$variants/$name.wasm"
}
plugin plain-1mib-stack ""
plugin plain-64k-stack "-C link-arg=-zstack-size=65536"
plugin regex-64k-stack "-C link-arg=-zstack-size=65536" --features regex

host() { # <name> [cargo args...]
    name=$1
    shift
    cargo build -q --release -p plugin-host "$@"
    cp target/release/plugin-host "$variants/$name"
}
host host-bare --no-default-features
host host-wasmi
host host-http --no-default-features --features http

roots=/etc/ssl/certs/ca-certificates.crt
[ -s "$roots" ] || roots=/etc/ssl/cert.pem

echo "# Results: $(uname -sm), $(rustc --version)"
echo
echo "## Binary sizes"
echo
for binary in host-bare host-wasmi host-http; do
    echo "- $binary: $(wc -c < "$variants/$binary" | tr -d ' ') bytes"
done
for wasm in plain-1mib-stack plain-64k-stack regex-64k-stack; do
    echo "- $wasm.wasm: $(wc -c < "$variants/$wasm.wasm" | tr -d ' ') bytes"
done
echo
"$variants/host-bare" idle

wasmi="$variants/host-wasmi"
for wasm in plain-1mib-stack plain-64k-stack; do
    for list in il index; do
        "$wasmi" wasmi "$variants/$wasm.wasm" "$fixtures/$list.m3u"
    done
done
"$wasmi" wasmi "$variants/plain-64k-stack.wasm" "$fixtures/index.m3u" --stream
for mode in eager lazy-translation lazy; do
    "$wasmi" wasmi "$variants/plain-64k-stack.wasm" "$fixtures/il.m3u" --mode "$mode" --refreshes 1
    "$wasmi" wasmi "$variants/regex-64k-stack.wasm" "$fixtures/il.m3u" --mode "$mode" --refreshes 1
done
# A 1 MiB cap on linear memory: the whole-body ABI cannot fit the big list and
# traps; the streaming ABI fits it with room to spare.
"$wasmi" wasmi "$variants/plain-64k-stack.wasm" "$fixtures/index.m3u" --memory-cap-kib 1024 --refreshes 1
"$wasmi" wasmi "$variants/plain-64k-stack.wasm" "$fixtures/index.m3u" --memory-cap-kib 1024 --refreshes 1 --stream

http="$variants/host-http"
il=https://iptv-org.github.io/iptv/countries/il.m3u
index=https://iptv-org.github.io/iptv/index.m3u
"$http" http "$il" "$index"
"$http" http "$il" "$index" --roots "$roots"
"$http" http "$il" "$index" --roots "$roots" --no-pool
