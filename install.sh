#!/bin/sh
# Installs lnxmaster to ~/.local/bin and runs it:
#   curl -fsSL https://raw.githubusercontent.com/matti/lnxmaster/main/install.sh | sh
# Arguments are passed to lnxmaster, e.g. `| sh -s -- --dry-run`.
set -eu

base="https://github.com/matti/lnxmaster/releases/latest/download"
bin_dir="$HOME/.local/bin"

arch=$(uname -m)
case "$arch" in
x86_64 | amd64) asset="lnxmaster-x86_64-linux" ;;
aarch64 | arm64) asset="lnxmaster-aarch64-linux" ;;
*)
	echo "Arkkitehtuuria ei tueta: $arch" >&2
	exit 1
	;;
esac

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

echo "Ladataan lnxmaster ($arch)..."
curl -fsSL "$base/$asset" -o "$tmp/$asset"
curl -fsSL "$base/$asset.sha256" -o "$tmp/$asset.sha256"
(cd "$tmp" && sha256sum -c "$asset.sha256" >/dev/null) || {
	echo "Tarkistussumma ei täsmää, asennus keskeytetty." >&2
	exit 1
}

mkdir -p "$bin_dir"
install -m 755 "$tmp/$asset" "$bin_dir/lnxmaster"
echo "Asennettu: $bin_dir/lnxmaster"

case ":$PATH:" in
*":$bin_dir:"*) ;;
*)
	# shellcheck disable=SC2016 # written literally into ~/.profile
	line='export PATH="$HOME/.local/bin:$PATH"'
	grep -qsxF "$line" "$HOME/.profile" || printf '\n%s\n' "$line" >>"$HOME/.profile"
	echo "Lisätty $bin_dir PATHiin (~/.profile), voimassa uusissa terminaaleissa."
	;;
esac

echo
"$bin_dir/lnxmaster" "$@"
