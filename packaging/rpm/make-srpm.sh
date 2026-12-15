#!/usr/bin/env bash
# Builds a self-contained SRPM: source tarball from the git checkout plus all
# Rust crates vendored, so the RPM build itself needs no network access.
# Usage: packaging/rpm/make-srpm.sh <outdir> [spec]
set -euo pipefail

outdir=$(realpath -m "${1:?usage: make-srpm.sh <outdir> [spec]}")
repo=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
spec=${2:-$repo/packaging/rpm/figment.spec}
name=$(rpmspec -q --srpm --qf '%{name}' "$spec")
version=$(rpmspec -q --srpm --qf '%{version}' "$spec")

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/src" "$outdir"

git -C "$repo" archive --format=tar.gz --prefix="$name-$version/" -o "$work/src/$name-$version.tar.gz" HEAD

mkdir "$work/vendor-tree"
tar -xzf "$work/src/$name-$version.tar.gz" -C "$work/vendor-tree"
(cd "$work/vendor-tree/$name-$version" && cargo vendor --locked --versioned-dirs vendor >/dev/null)
tar --owner=0 --group=0 --numeric-owner -cJf "$work/src/$name-$version-vendor.tar.xz" -C "$work/vendor-tree/$name-$version" vendor

rpmbuild -bs "$spec" \
  --define "_sourcedir $work/src" \
  --define "_srcrpmdir $outdir"
