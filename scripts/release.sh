#!/usr/bin/env bash
# A release in one command, from the dev repository's main: the version where it is written, the
# changelog's section, a signed commit, the public tree synced and its workflows waited for (CI, and
# E2E: up to half an hour), signed tags on both repositories, the GitHub release, the stable package's
# tarball checksum and, with --aur, the two AUR packages. What the 0.3.2-alpha and 0.3.3-alpha
# releases did by hand.
#
#   scripts/release.sh <version> --summary "<text>" [--dry-run] [--aur] [--public <clone>]
#                      [--aur-dir <dir>] [--notes <file>] [--trailer "<line>"]
#
#   <version>   1.2.3, 1.2.3-alpha, 1.2.3-beta.1 or 1.2.3-rc.1: Cargo's and the man pages' as it
#               is, the tag v<version>, the heading "## <version> — <date>" for CHANGELOG.md's
#               "## Unreleased", the stable PKGBUILD's _tag and its pkgver without the dashes
#               (1.0.0beta.1: pacman sorts it before 1.0.0), AppStream's with a tilde (1.0.0~beta.1:
#               the same). A pre-release (alpha, beta, rc) is a GitHub pre-release.
#   --summary   a sentence or two: the release in the metainfo, the commit message's body
#   --dry-run   the checks, then every step printed and none done; the files change in a copy,
#               shown as a diff
#   --aur       commit and push the AUR packages hyprseat and hyprseat-git (their PKGBUILD, install
#               file and .SRCINFO) as the public clone's user, through the 1Password SSH agent when
#               it runs (AUR_SSH_AUTH_SOCK names another). Without it those steps are printed.
#   --public    a clone of the public repository, its user.email a GitHub noreply address
#               (default: $HYPRSEAT_PUBLIC, or ../hyprseat-public next to this checkout)
#   --aur-dir   where the AUR clones are (default: $HYPRSEAT_AUR, or ../aur next to this checkout)
#   --notes     the GitHub release's text (default: the changelog's section)
#   --trailer   a last line for the dev repository's commit messages (an attribution)
#
# It stops at the first step that fails; the steps before it, printed with +, stay done. The same
# command again goes on from there: what is done already is printed with = and not done twice.
set -euo pipefail

here=$(cd "$(dirname "$0")/.." && pwd)
usage() {
    sed -n '7,8p' "$0" >&2
    exit 2
}

version='' summary='' notes='' trailer='' dry=0 aur=0
public=${HYPRSEAT_PUBLIC:-$here/../hyprseat-public}
aurdir=${HYPRSEAT_AUR:-$here/../aur}
while (( $# )); do
    case $1 in
        --summary) summary=${2:?--summary: a text}; shift 2 ;;
        --dry-run) dry=1; shift ;;
        --aur) aur=1; shift ;;
        --public) public=${2:?--public: a clone}; shift 2 ;;
        --aur-dir) aurdir=${2:?--aur-dir: a directory}; shift 2 ;;
        --notes) notes=${2:?--notes: a file}; shift 2 ;;
        --trailer) trailer=${2:?--trailer: a line}; shift 2 ;;
        -*) usage ;;
        *) [[ -z $version ]] || usage; version=$1; shift ;;
    esac
done
[[ -n $version && -n $summary ]] || usage

# ---- the version, as each place writes it ----
[[ $version =~ ^([0-9]+\.[0-9]+\.[0-9]+)(-((alpha|beta|rc)(\.[0-9]+)?))?$ ]] ||
    { echo "$version: a version is 1.2.3, 1.2.3-alpha, 1.2.3-beta.1 or 1.2.3-rc.1" >&2; exit 2; }
pre=${BASH_REMATCH[3]}
tag=v$version
pkgver=${version//-/}
appstream=${BASH_REMATCH[1]}${pre:+~$pre}
kind=stable
[[ -z $pre ]] || kind=development
date=$(date +%F)
metainfo=packaging/metainfo/io.github.hyprseat.Hyprseat.metainfo.xml
files=(Cargo.toml CHANGELOG.md packaging/man/hyprseat.1 packaging/man/hyprseatd.8 "$metainfo"
       packaging/arch/hyprseat/PKGBUILD packaging/arch/hyprseat-git/PKGBUILD)
# what the -git package's pkgver() makes of `git describe`
describe_sed=$(sed -n "s/.*git describe --long --tags --abbrev=7 | sed '\(.*\)'\$/\1/p" \
    "$here/packaging/arch/hyprseat-git/PKGBUILD")

tmp=$(mktemp -d)
# what puts back the files a step has changed until it has committed them (the signing agent may say
# no): the next run finds its repositories clean
undo=()
# (and the worktree sync_public makes there, if it stopped halfway)
trap 'rm -rf "$tmp"; (( dry )) || git -C "$here" worktree prune; "${undo[@]}"' EXIT

say() { printf '==> %s\n' "$*"; }
failed=0 left=0
# a check that did not pass: it stops a release; a dry run goes on, to show the rest
fail() {
    printf '  ! %s\n' "$*" >&2
    (( dry )) || exit 1
    failed=1
}
# a step that changes something: printed, and done unless this is a dry run
run() {
    left=1
    printf '  +'
    printf ' %q' "$@"
    printf '\n'
    (( dry )) || "$@"
}
# whether a step is done, by an earlier run: <what to say of it> <the command that tells>. In a dry
# run nothing after a step still to do can be
have() {
    (( ! dry || ! left )) && "${@:2}" >/dev/null 2>&1 || return 1
    printf '  = %s\n' "$1"
}
# whether <repo> is where its origin (or <ref>) has it
pushed() { [[ $(git -C "$1" rev-parse HEAD) == "$(git -C "$1" rev-parse "${2:-origin/main}")" ]]; }
# whether <repo> has the tag, on a commit of its main that has this version; and its origin too
tagged() {
    git -C "$1" merge-base --is-ancestor "$tag^{commit}" HEAD 2>/dev/null &&
        grep -qxF "_tag=$version" <<<"$(git -C "$1" show "$tag:packaging/arch/hyprseat/PKGBUILD")"
}
tag_pushed() { git -C "$1" ls-remote --exit-code origin "refs/tags/$tag"; }

# the public repository's tests, by the names of their workflows: a release wants both green
workflows=(CI E2E)

say "Hyprseat $version: tag $tag, Cargo $version, pkgver $pkgver, AppStream $appstream ($kind)"

# ---- checks ----
say "Checks"
for t in git gh curl sha256sum cargo vercmp makepkg; do
    command -v "$t" >/dev/null || fail "$t is missing"
done
[[ -n $describe_sed ]] || fail "packaging/arch/hyprseat-git/PKGBUILD: no pkgver() sed"
[[ $(git -C "$here" rev-parse --abbrev-ref HEAD) == main ]] || fail "$here is not on main"
git -C "$here" diff --quiet HEAD -- || fail "$here has changes not committed"
(( dry )) || git -C "$here" fetch -q origin
git -C "$here" merge-base --is-ancestor origin/main HEAD 2>/dev/null || fail "$here is behind origin/main"
# an earlier run of this release has written and committed the version: this one goes on from there
current=$(sed -n 's/^_tag=//p' "$here/packaging/arch/hyprseat/PKGBUILD")
again=0
[[ $current != "$version" ]] || again=1
untagged() { ! git -C "$1" rev-parse -q --verify "refs/tags/$tag" >/dev/null || { (( again )) && tagged "$1"; }; }
untagged "$here" || fail "$here already has $tag, and not for this"
repo='' name='' email=''
if [[ -d $public/.git ]]; then
    (( dry )) || git -C "$public" fetch -q origin
    [[ -z $(git -C "$public" --no-optional-locks status --porcelain) ]] || fail "$public has changes not committed"
    [[ $(git -C "$public" rev-parse --abbrev-ref HEAD) == main ]] || fail "$public is not on main"
    pushed "$public" || { (( again )) && git -C "$public" merge-base --is-ancestor origin/main HEAD; } ||
        fail "$public is not at origin/main"
    untagged "$public" || fail "$public already has $tag, and not for this"
    repo=$(git -C "$public" remote get-url origin | sed -E 's#^(git@github\.com:|https://github\.com/)##; s#\.git$##')
    name=$(git -C "$public" config user.name || true)
    email=$(git -C "$public" config user.email || true)
    [[ $email == *@users.noreply.github.com ]] || fail "$public: user.email is not a GitHub noreply address"
    head=$(git -C "$public" rev-parse HEAD)
    # (an earlier run may have stopped on one: this one waits for it below)
    for w in "${workflows[@]}"; do
        ran=$(gh run list -R "$repo" --workflow "$w" --commit "$head" --json status,conclusion \
            --jq '.[0] | "\(.status) \(.conclusion)"' 2>/dev/null || true)
        (( again )) || [[ $ran == "completed success" ]] || fail "the public $w of ${head:0:7} is ${ran:-not there}"
    done
else
    fail "$public is not a clone of the public repository (--public)"
fi
url=$(sed -n "s/^url='\(.*\)'$/\1/p" "$here/packaging/arch/hyprseat/PKGBUILD")
[[ -z $repo || $url == "https://github.com/$repo" ]] || fail "the PKGBUILD's url ($url) is not $repo's"
repo=${repo:-${url#https://github.com/}}
if (( again )); then
    # of the day it was begun
    date=$(awk -v h="## $version — " 'index($0, h) == 1 { print substr($0, length(h) + 1); exit }' "$here/CHANGELOG.md")
    [[ -n $date ]] || fail "CHANGELOG.md has no \"## $version — <date>\""
else
    (( $(vercmp "$pkgver" "${current//-/}") > 0 )) || fail "$version does not come after $current"
    awk '/^## Unreleased$/ { on = 1; next } on && /^## / { exit } on && /[^[:space:]]/ { found = 1 }
         END { exit !found }' "$here/CHANGELOG.md" || fail "CHANGELOG.md has no \"## Unreleased\" with something in it"
fi
if (( aur )); then
    for p in hyprseat hyprseat-git; do
        if [[ ! -d $aurdir/$p/.git ]]; then
            fail "$aurdir/$p is not a clone (--aur-dir)"
        elif [[ -n $(git -C "$aurdir/$p" --no-optional-locks status --porcelain) ]]; then
            fail "$aurdir/$p has changes not committed"
        fi
    done
fi
[[ -z $notes || -r $notes ]] || fail "$notes cannot be read"
# the security pages say alpha or beta when this version is one, and neither when it is not
stage=${pre%%.*}
for f in SECURITY.md site/src/content/docs/help/security.md site/src/content/docs/it/help/security.md; do
    said=$(grep -soiwE 'alpha|beta' "$here/$f" | tr '[:upper:]' '[:lower:]' | sort -u | paste -sd ' ' || true)
    [[ $said == "${stage/rc/}" ]] || fail "$f says \"$said\", and this release is ${stage:-stable}"
done

# ---- the version where it is written ----
# under <root>: Cargo.toml, the changelog's heading, the man pages, a metainfo release, the PKGBUILDs
bump() {
    local root=$1 m text
    sed -i -E '/^\[workspace\.package\]$/,/^\[/ s/^version = "[^"]*"$/version = "'"$version"'"/' "$root/Cargo.toml"
    sed -i "s/^## Unreleased\$/## $version — $date/" "$root/CHANGELOG.md"
    for m in hyprseat.1 hyprseatd.8; do
        sed -i -E '1s/^(\.TH [A-Z]+ [0-9]) [0-9-]+ "Hyprseat [^"]*"/\1 '"$date"' "Hyprseat '"$version"'"/' \
            "$root/packaging/man/$m"
    done
    text=$(printf '%s' "$summary" | fold -s -w 90 |
        sed 's/ *$//; s/&/\&amp;/g; s/</\&lt;/g; s/>/\&gt;/g; 2,$s/^/        /')
    RELEASE="    <release version=\"$appstream\" date=\"$date\" type=\"$kind\">
      <description>
        <p>$text</p>
      </description>
    </release>" awk '{ print } /^  <releases>$/ && !done { print ENVIRON["RELEASE"]; done = 1 }' \
        "$root/$metainfo" > "$root/$metainfo.new"
    mv "$root/$metainfo.new" "$root/$metainfo"
    sed -i "s/^_tag=.*/_tag=$version/; s/^pkgrel=.*/pkgrel=1/" "$root/packaging/arch/hyprseat/PKGBUILD"
    sed -i "s/^pkgver=.*/pkgver=$pkgver.r0.g0000000/; s/^pkgrel=.*/pkgrel=1/" \
        "$root/packaging/arch/hyprseat-git/PKGBUILD"
}
# whether the bump took everywhere under <root>: a pattern that matched nothing changed nothing
bumped() {
    local root=$1 ok=0
    grep -qxF "version = \"$version\"" "$root/Cargo.toml" || { echo "Cargo.toml: not bumped" >&2; ok=1; }
    grep -qxF "## $version — $date" "$root/CHANGELOG.md" || { echo "CHANGELOG.md: no heading" >&2; ok=1; }
    grep -qF ".TH HYPRSEAT 1 $date \"Hyprseat $version\"" "$root/packaging/man/hyprseat.1" ||
        { echo "hyprseat.1: not bumped" >&2; ok=1; }
    grep -qF ".TH HYPRSEATD 8 $date \"Hyprseat $version\"" "$root/packaging/man/hyprseatd.8" ||
        { echo "hyprseatd.8: not bumped" >&2; ok=1; }
    grep -qF "<release version=\"$appstream\" date=\"$date\" type=\"$kind\">" "$root/$metainfo" ||
        { echo "$metainfo: no release" >&2; ok=1; }
    grep -qxF "_tag=$version" "$root/packaging/arch/hyprseat/PKGBUILD" ||
        { echo "hyprseat/PKGBUILD: not bumped" >&2; ok=1; }
    grep -qxF "pkgver=$pkgver.r0.g0000000" "$root/packaging/arch/hyprseat-git/PKGBUILD" ||
        { echo "hyprseat-git/PKGBUILD: not bumped" >&2; ok=1; }
    return $ok
}
# this version's section of <changelog>
section() {
    awk -v h="## $version — $date" '$0 == h { on = 1; next } on && /^## / { exit } on' "$1" | sed '/./,$!d'
}

say "Version $version in ${files[*]}"
changelog=$here/CHANGELOG.md
if ! have "committed, of $date" test $again = 1; then
    if (( dry )); then
        for f in "${files[@]}"; do
            mkdir -p "$tmp/copy/$(dirname "$f")"
            cp "$here/$f" "$tmp/copy/$f"
        done
        bump "$tmp/copy"
        bumped "$tmp/copy" || fail "the bump above did not take everywhere"
        for f in "${files[@]}"; do
            diff -u --label "a/$f" --label "b/$f" "$here/$f" "$tmp/copy/$f" | sed 's/^/    /' || true
        done
        changelog=$tmp/copy/CHANGELOG.md
    else
        undo=(git -C "$here" checkout -q HEAD -- "${files[@]}" Cargo.lock)
        bump "$here"
        bumped "$here"
    fi
    run cargo update --manifest-path "$here/Cargo.toml" --workspace --offline --quiet
    message=$(printf 'Hyprseat %s\n\n%s\n' "$version" "$(printf '%s' "$summary" | fold -s -w 72 | sed 's/ *$//')"
              [[ -z $trailer ]] || printf '\n%s\n' "$trailer")
    run git -C "$here" add -- "${files[@]}" Cargo.lock
    run git -C "$here" commit -q -S -m "$message"
    undo=()
fi
have "pushed" pushed "$here" || run git -C "$here" push -q origin main

# ---- the public repository ----
# The public tree of HEAD as one commit in the public clone, pushed: from a clean worktree of HEAD,
# as release-sync.sh wants it (this checkout may hold more than HEAD).
sync_public() {
    left=1
    if (( dry )); then
        printf '  + %s\n' "git -C ${here@Q} worktree add --detach <tmp> HEAD" \
            "(cd <tmp> && bash scripts/release-sync.sh ${public@Q} ${1@Q})" \
            "git -C ${here@Q} worktree remove --force <tmp>" "git -C ${public@Q} push -q"
        return
    fi
    git -C "$here" worktree add -q --detach "$tmp/tree" HEAD
    if ! (cd "$tmp/tree" && bash scripts/release-sync.sh "$public" "$1"); then
        git -C "$here" worktree remove --force "$tmp/tree"
        exit 1
    fi
    git -C "$here" worktree remove --force "$tmp/tree"
    git -C "$public" push -q
}
# The workflows of the public HEAD, to their end: a failure stops the release. (The next push would
# cancel an E2E still running: the tagged commit would never have its verdict.)
wait_workflows() {
    local head w id
    if (( dry )); then
        for w in "${workflows[@]}"; do
            printf '  + %s\n' "gh run watch -R $repo <the $w run of the public HEAD> --exit-status"
        done
        return
    fi
    head=$(git -C "$public" rev-parse HEAD)
    for w in "${workflows[@]}"; do
        id=''
        for _ in $(seq 60); do
            id=$(gh run list -R "$repo" --workflow "$w" --commit "$head" --json databaseId --jq '.[0].databaseId // empty')
            [[ -z $id ]] || break
            sleep 5
        done
        [[ -n $id ]] || { echo "no $w run of ${head:0:7} after five minutes" >&2; exit 1; }
        echo "  the $w of ${head:0:7}: https://github.com/$repo/actions/runs/$id"
        gh run watch -R "$repo" "$id" --exit-status >/dev/null ||
            { echo "the public $w failed: gh run view -R $repo $id --log-failed" >&2; exit 1; }
    done
}

say "The public repository, and its workflows (${workflows[*]})"
# the commit it is made from, for the tag here: main may go on while those run, or before a run
# that stopped is taken up again
from=refs/release/$tag
if ! have "synced, its workflows passed: $tag is on it" tagged "$public"; then
    (( dry )) || git -C "$here" update-ref "$from" HEAD
    sync_public "Hyprseat $version"
    wait_workflows
fi

say "Tags $tag, signed"
have "$public has it" tagged "$public" || run git -C "$public" tag -s "$tag" -m "Hyprseat $version"
have "pushed" tag_pushed "$public" || run git -C "$public" push -q origin "$tag"
if ! have "$here has it" tagged "$here"; then
    run git -C "$here" tag -s "$tag" -m "Hyprseat $version" \
        "$(git -C "$here" rev-parse -q --verify "$from" || echo HEAD)"
    (( dry )) || git -C "$here" update-ref -d "$from"
fi
have "pushed" tag_pushed "$here" || run git -C "$here" push -q origin "$tag"

say "The GitHub release"
if ! have "published" gh release view "$tag" -R "$repo"; then
    if [[ -z $notes ]]; then
        notes=$tmp/notes.md
        section "$changelog" > "$notes"
        [[ -s $notes ]] || fail "no notes: CHANGELOG.md's section is empty"
        if (( dry )); then
            sed -n '1,8p' "$notes" | sed 's/^/    | /'
            printf '    | (%s lines)\n' "$(wc -l < "$notes")"
        fi
    fi
    flags=(--latest)
    [[ -z $pre ]] || flags=(--prerelease)
    run gh release create "$tag" -R "$repo" --verify-tag "${flags[@]}" --title "Hyprseat $version" --notes-file "$notes"
fi

say "The stable package's tarball"
tarball=$url/archive/refs/tags/$tag.tar.gz
stable=packaging/arch/hyprseat/PKGBUILD
sha=''
if (( ! dry || ! left )); then
    sha=$(curl -fsSL "$tarball" | sha256sum | cut -d' ' -f1)
    [[ $sha =~ ^[0-9a-f]{64}$ ]] || { echo "no checksum for $tarball" >&2; exit 1; }
    echo "  $sha"
fi
# whether the PKGBUILD on stdin has that checksum
summed() { grep "^sha256sums=('$sha'"; }
summed_here() { summed < "$here/$stable"; }
summed_public() { git -C "$public" show "HEAD:$stable" | summed && pushed "$public"; }
if ! have "in $stable" summed_here; then
    if (( dry )); then
        printf '  + %s\n' "curl -fsSL $tarball | sha256sum: the first of $stable's sha256sums"
    else
        undo=(git -C "$here" checkout -q HEAD -- "$stable")
        sed -i -E "s/^sha256sums=\('[0-9a-f]{64}'/sha256sums=('$sha'/" "$here/$stable"
        summed_here >/dev/null || { echo "$stable: the checksum did not go in" >&2; exit 1; }
    fi
    message=$(printf "The stable package builds from %s's tarball\n" "$tag"; [[ -z $trailer ]] || printf '\n%s\n' "$trailer")
    run git -C "$here" commit -q -S -m "$message" -- "$stable"
    undo=()
fi
have "pushed" pushed "$here" || run git -C "$here" push -q origin main
have "the public repository has it" summed_public || sync_public "The stable package builds from $tag's tarball"

# ---- the AUR ----
say "The AUR packages"
# whether an AUR clone has this version: the stable package's tarball, or a -git version after it
in_aur() {
    if [[ $1 == hyprseat ]]; then
        git -C "$aurdir/$1" show HEAD:PKGBUILD | summed
    else
        git -C "$aurdir/$1" show HEAD:PKGBUILD | grep "^pkgver=${pkgver//./\\.}\.r"
    fi
}
if (( aur )); then
    sock=${AUR_SSH_AUTH_SOCK:-$HOME/.1password/agent.sock}
    [[ -S $sock ]] || sock=${SSH_AUTH_SOCK:-}
    for p in hyprseat hyprseat-git; do
        if ! have "$aurdir/$p has $version" in_aur "$p"; then
            (( dry )) || undo=(git -C "$aurdir/$p" checkout -q HEAD -- .)
            run cp "$here/packaging/arch/$p/PKGBUILD" "$here/packaging/arch/$p/hyprseat.install" "$aurdir/$p/"
            if [[ $p == hyprseat-git ]]; then
                # the version its pkgver() gives the public HEAD now
                if (( dry )); then
                    gitver="$pkgver.r1.g<public HEAD>"
                else
                    gitver=$(git -C "$public" describe --long --tags --abbrev=7 | sed "$describe_sed")
                fi
                run sed -i "s/^pkgver=.*/pkgver=$gitver/" "$aurdir/$p/PKGBUILD"
            fi
            printf '  + %s\n' "(cd ${aurdir@Q}/$p && makepkg --printsrcinfo > .SRCINFO)"
            (( dry )) || (cd "$aurdir/$p" && makepkg --printsrcinfo > .SRCINFO)
            run git -C "$aurdir/$p" -c user.name="$name" -c user.email="$email" -c commit.gpgsign=false \
                commit -q -am "Hyprseat $version"
            undo=()
        fi
        have "pushed" pushed "$aurdir/$p" '@{upstream}' || run env SSH_AUTH_SOCK="$sock" git -C "$aurdir/$p" push -q
        if (( ! dry )); then
            [[ $(git -C "$aurdir/$p" ls-remote origin HEAD | cut -f1) == "$(git -C "$aurdir/$p" rev-parse HEAD)" ]] ||
                { echo "$aurdir/$p: the push did not arrive" >&2; exit 1; }
        fi
    done
else
    echo "  (without --aur) in $aurdir/hyprseat and hyprseat-git: their PKGBUILD and hyprseat.install"
    echo "  from packaging/arch, the -git one's pkgver as its pkgver() gives the public HEAD,"
    echo "  makepkg --printsrcinfo > .SRCINFO, a commit as the public clone's user, a push"
fi

if (( dry )); then
    if (( failed )); then
        say "A dry run: nothing changed. The checks marked ! would stop a release."
    else
        say "A dry run: nothing changed."
    fi
else
    say "Hyprseat $version: https://github.com/$repo/releases/tag/$tag"
    echo "  Left: both packages built, installed together and removed in a clean Arch container."
fi
