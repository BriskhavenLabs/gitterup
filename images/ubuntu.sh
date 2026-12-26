#!/usr/bin/env bash
# Prepare a new, empty Ubuntu guest for disposable builds.
# No arguments. Requires root inside the guest. Fails closed on an unsupported
# image, a failed download, an invalid digest, or a failed isolation check.
set -euo pipefail
source /etc/os-release
[[ "$ID" == ubuntu && "$VERSION_ID" == 24.04 ]]
case "$(uname -m)" in
    aarch64) arch=arm64; digest=e281e58381a03c67a5f4387b0323ac57c879e24872a46e14570b1ef0690f49d0 ;;
    x86_64) arch=x64; digest=54f810059f43463d2caf9d57fec2fc04fab8f57fd207c6d77be57ff7f07ba11f ;;
    *) exit 1 ;;
esac
test "$(id -u)" = 0
test ! -d /Users
test ! -e /var/run/docker.sock
test -f /run/systemd/resolve/resolv.conf
systemd-detect-virt --vm >/dev/null
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -qy build-essential curl git gh jq unzip zip ca-certificates libicu74 libkrb5-3 libssl3t64 zlib1g nftables
useradd -m -s /bin/bash job
install -d -o job -g job /home/job/actions /opt/hostedtoolcache
cd /tmp
release=2.339.1
archive=actions-runner-linux-$arch-$release.tar.gz
curl --fail --silent --show-error --location --retry 3 "https://github.com/actions/runner/releases/download/v$release/$archive" -o "$archive"
echo "$digest  $archive" | sha256sum -c -
sudo -u job tar -xzf "$archive" -C /home/job/actions
rm "$archive"
dns=$(awk '$1=="nameserver" && $2 ~ /^[0-9.]+$/ {print $2;exit}' /run/systemd/resolve/resolv.conf)
test -n "$dns"
cat >/etc/nftables.conf <<RULES
#!/usr/sbin/nft -f
flush ruleset
table inet build {
 chain outbound {
  type filter hook output priority 0; policy accept;
  ct state established,related accept
  oifname "lo" accept
  ip daddr $dns udp dport 53 accept
  ip daddr $dns tcp dport 53 accept
  udp sport 68 udp dport 67 accept
  ip daddr { 0.0.0.0/8, 10.0.0.0/8, 100.64.0.0/10, 169.254.0.0/16, 172.16.0.0/12, 192.168.0.0/16, 224.0.0.0/4 } reject
  meta nfproto ipv6 reject
 }
}
RULES
systemctl enable nftables
systemctl restart nftables
sudo -u job curl --max-time 15 -fsS -o /dev/null https://api.github.com
sudo -u job /home/job/actions/bin/Runner.Listener --version
if sudo -u job sudo -n true 2>/dev/null; then exit 1; fi
touch /etc/gitterup-ready
