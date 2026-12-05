#!/bin/sh
# Publish the current tree as ONE commit on top of the public main. The working history never leaves the
# machine: only the tree travels, under the publishing identity. Nothing is pushed unless the tree AND
# the commit text are provably free of personal data.
# Settings, REQUIRED, never guessed (missing => refused):
#   git config assay.publishUrl     the public repository's HTTPS URL
#   git config assay.publishName    the publishing author name
#   git config assay.publishEmail   the publishing author email (the publisher's public contact)
#   ASSAY_PUBLISH_TOKEN             a token allowed to push there (environment only, never stored in git)
#   PERSONAL_DATA_GUARD_TERMS_FILE  the private list (the same as the pre-commit hook)
#   ASSAY_TARGET                    optional: build on a RAM disk (tools/compile-in-ram.ps1)
# Usage: sh tools/publish.sh <message file>   (the public message: English, no session link, no name)
# WARNING: NEVER push the working branch itself to the public URL: its authors and messages are private.
set -eu
die() { echo "publish REFUSED: $*" >&2; exit 1; }
msg=${1:-}; [ -n "$msg" ] && [ -r "$msg" ] || die "give the public commit message file"
url=$(git config assay.publishUrl) || die "git config assay.publishUrl is unset"
name=$(git config assay.publishName) || die "git config assay.publishName is unset"
email=$(git config assay.publishEmail) || die "git config assay.publishEmail is unset"
[ -n "${ASSAY_PUBLISH_TOKEN:-}" ] || die "ASSAY_PUBLISH_TOKEN is unset"
[ -n "${PERSONAL_DATA_GUARD_TERMS_FILE:-}" ] && [ -r "$PERSONAL_DATA_GUARD_TERMS_FILE" ] || die "PERSONAL_DATA_GUARD_TERMS_FILE unset or unreadable"
[ -z "$(git status --porcelain)" ] || die "uncommitted changes: commit them first (the pre-commit hook judges them)"
auth="Authorization: Basic $(printf 'x-access-token:%s' "$ASSAY_PUBLISH_TOKEN" | base64 | tr -d '\n')"
git -c http.extraHeader="$auth" fetch -q "$url" main || die "cannot read the public main"
parent=$(git rev-parse FETCH_HEAD)
[ "$(git rev-parse "$parent^{tree}")" != "$(git rev-parse "HEAD^{tree}")" ] || die "nothing to publish: the public tree is already this one"
# The judge is `assay gates` built from THIS tree (never an installed copy that may predate it).
root=$(pwd)
if [ -n "${ASSAY_TARGET:-}" ]; then
  powershell -NoProfile -File tools/compile-in-ram.ps1 build -q -p assay <&- >&2 || die "assay does not build"
  gates="$(cygpath -u "$ASSAY_TARGET" 2>/dev/null || echo "$ASSAY_TARGET")/debug/assay"
else
  cargo build -q -p assay <&- >&2 || die "assay does not build"
  gates="${CARGO_TARGET_DIR:-$root/target}/debug/assay"
fi
# The commit text is judged like a tracked file: a throwaway repository holding only that text.
scan=$(mktemp -d); trap 'rm -rf "$scan"' EXIT
grep -v -i -e "^Co-Authored-By:" -e "^[a-z-]*-Session:" "$msg" > "$scan/message.txt" || true
cmp -s "$msg" "$scan/message.txt" || die "the message carries a co-author or session line: public messages carry neither"
(cd "$scan" && git init -q && git add message.txt && "$gates" gates <&-) || die "the message fails the shared gates (read above)"
"$gates" gates <&- || die "the tree fails the shared gates (read above)"
commit=$(GIT_AUTHOR_NAME="$name" GIT_AUTHOR_EMAIL="$email" GIT_COMMITTER_NAME="$name" GIT_COMMITTER_EMAIL="$email" \
  git commit-tree "HEAD^{tree}" -p "$parent" -F "$msg")
git -c http.extraHeader="$auth" push -q "$url" "$commit:refs/heads/main" || die "push refused"
echo "published $commit on top of $parent"
