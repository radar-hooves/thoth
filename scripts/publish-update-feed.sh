#!/usr/bin/env bash
# The file installed copies read to find an update: latest.json on the `updates`
# branch, naming each asset by its API address, which a private repository serves
# to a login that may read it. The release's own latest.json is left as it is.
# Usage: publish-update-feed.sh <tag>   (a published release; only the latest one moves the feed)
# With DRY_RUN set, print the feed and write nothing.
set -euo pipefail
tag=$1
repo=${GITHUB_REPOSITORY:?}

latest=$(gh release view --repo "$repo" --json tagName --jq .tagName)
[[ -n "${DRY_RUN:-}" || "$latest" == "$tag" ]] || { echo "$tag is not the latest release; the feed stays."; exit 0; }

dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
gh release download "$tag" --repo "$repo" --dir "$dir" --pattern latest.json
gh api "repos/$repo/releases/tags/$tag" --jq '[.assets[] | {key: .browser_download_url, value: .url}] | from_entries' > "$dir/assets.json"
# A platform whose asset is missing fails here rather than shipping a dead address.
jq --slurpfile assets "$dir/assets.json" \
    '.platforms |= map_values(.url = ($assets[0][.url] // error("no asset for \(.url)")))' \
    "$dir/latest.json" > "$dir/feed.json"

if [[ -n "${DRY_RUN:-}" ]]; then
    cat "$dir/feed.json"
    exit 0
fi

# One commit with no parent: the branch holds the current feed and no history.
tree=$(jq -n --rawfile feed "$dir/feed.json" '{tree: [{path: "latest.json", mode: "100644", type: "blob", content: $feed}]}' \
    | gh api "repos/$repo/git/trees" --input - --jq .sha)
commit=$(gh api "repos/$repo/git/commits" -f message="Update feed for $tag" -f tree="$tree" --jq .sha)
if gh api "repos/$repo/git/ref/heads/updates" >/dev/null 2>&1; then
    gh api --method PATCH "repos/$repo/git/refs/heads/updates" -f sha="$commit" -F force=true >/dev/null
else
    gh api "repos/$repo/git/refs" -f ref=refs/heads/updates -f sha="$commit" >/dev/null
fi
echo "The update feed names $tag."
