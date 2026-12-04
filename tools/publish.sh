#!/bin/sh
# Publish the current tree as ONE commit on top of the public main. The working history never leaves the
# machine: only the tree travels, under the publishing identity. Nothing is pushed unless the tree AND
# the commit text are provably free of personal data.
# Settings, REQUIRED, never guessed (missing => refused):
#   git config assay.publishUrl     the public repository's HTTPS URL
#   git config assay.publishName    the publishing author name
#   git config assay.publishEmail   the publishing author email (the publisher's public contact)
#   ASSAY_PUBLISH_TOKEN             a token allowed to push there (environment only, never stored in git)
#   PERSONAL_DATA_GUARD_SCANNER     path of the scanner's bin/scan.js (the same as the pre-commit hook)
# Usage: sh tools/publish.sh <message file>   (the public message: English, no session link, no name)
# WARNING: NEVER push the working branch itself to the public URL: its authors and messages are private.
set -eu
die() { echo "publish REFUSED: $*" >&2; exit 1; }
msg=${1:-}; [ -n "$msg" ] && [ -r "$msg" ] || die "give the public commit message file"
url=$(git config assay.publishUrl) || die "git config assay.publishUrl is unset"
name=$(git config assay.publishName) || die "git config assay.publishName is unset"
email=$(git config assay.publishEmail) || die "git config assay.publishEmail is unset"
[ -n "${ASSAY_PUBLISH_TOKEN:-}" ] || die "ASSAY_PUBLISH_TOKEN is unset"
[ -n "${PERSONAL_DATA_GUARD_SCANNER:-}" ] && [ -f "$PERSONAL_DATA_GUARD_SCANNER" ] || die "PERSONAL_DATA_GUARD_SCANNER does not name the scanner"
[ -z "$(git status --porcelain)" ] || die "uncommitted changes: commit them first (the pre-commit hook judges them)"
auth="Authorization: Basic $(printf 'x-access-token:%s' "$ASSAY_PUBLISH_TOKEN" | base64 | tr -d '\n')"
git -c http.extraHeader="$auth" fetch -q "$url" main || die "cannot read the public main"
parent=$(git rev-parse FETCH_HEAD)
[ "$(git rev-parse "$parent^{tree}")" != "$(git rev-parse "HEAD^{tree}")" ] || die "nothing to publish: the public tree is already this one"
# The commit text is judged like a tracked file: a throwaway repository holding only that text.
scan=$(mktemp -d); trap 'rm -rf "$scan"' EXIT
grep -v -i -e "^Co-Authored-By:" -e "^[a-z-]*-Session:" "$msg" > "$scan/message.txt" || true
cmp -s "$msg" "$scan/message.txt" || die "the message carries a co-author or session line: public messages carry neither"
(cd "$scan" && git init -q && git add message.txt && node "$PERSONAL_DATA_GUARD_SCANNER" <&-) || die "personal data in the message (read above)"
node "$PERSONAL_DATA_GUARD_SCANNER" <&- || die "personal data in the tree (read above)"
commit=$(GIT_AUTHOR_NAME="$name" GIT_AUTHOR_EMAIL="$email" GIT_COMMITTER_NAME="$name" GIT_COMMITTER_EMAIL="$email" \
  git commit-tree "HEAD^{tree}" -p "$parent" -F "$msg")
git -c http.extraHeader="$auth" push -q "$url" "$commit:refs/heads/main" || die "push refused"
echo "published $commit on top of $parent"
