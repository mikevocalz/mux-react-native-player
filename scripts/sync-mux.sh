#!/usr/bin/env bash
# Only run from the trusted fork main branch. Never check out or run upstream code here.
set -euo pipefail
repo=mikevocalz/mux-react-native-player
upstream=https://github.com/muxinc/Mux-React-Native-Player.git
[[ ${GITHUB_REPOSITORY,,} == "$repo" && $GITHUB_REF == refs/heads/main ]] || exit 2

report() {
  echo "$*"
  if [[ -n ${GITHUB_STEP_SUMMARY:-} ]]; then printf '%s\n\n' "$*" >> "$GITHUB_STEP_SUMMARY"; fi
}
stop() {
  report "$*"
  echo "::error::Upstream sync needs review. See the job summary."
  exit 1
}

git fetch --quiet --no-tags origin refs/heads/main
base=$(git rev-parse FETCH_HEAD)
git fetch --quiet --no-tags "$upstream" refs/heads/main
tip=$(git rev-parse FETCH_HEAD)
report "Fork main $base · Mux main $tip"
if git merge-base --is-ancestor "$tip" "$base"; then
  report "All upstream commits are in the fork."
  exit 0
fi

# Queue later upstream commits behind a review in progress. Never mutate a reviewed branch.
branch=sync/mux-$tip
open=$(gh api --paginate "repos/$repo/pulls?state=open&base=main&per_page=100" \
  --jq '.[] | select(.head.repo.id == .base.repo.id and (.head.ref | startswith("sync/mux-"))) | .html_url')
if [[ -n $open ]]; then
  report "Pending review at $open. Later commits will be collected after this review."
  exit 0
fi
closed=$(gh api "repos/$repo/pulls?state=closed&base=main&head=mikevocalz:$branch" --jq '.[0].html_url // empty')
if [[ -n $closed ]]; then
  stop "Review $closed was closed without preserving upstream history. Inspect it before reopening or merging the upstream commit locally."
fi

if ! result=$(git merge-tree --write-tree "$base" "$tip"); then
  stop "Merge conflict or unrelated history. Resolve $tip against $base on a separate branch using the manual recovery steps in .github/UPSTREAM.md."
fi
tree=${result%%$'\n'*}
if ! git diff --quiet "$base" "$tree" -- .github/workflows; then
  stop "The incoming tree changes Actions workflows. Review $tip manually as described in .github/UPSTREAM.md."
fi

# Recover from a transient PR API failure without force-pushing over an existing branch.
remote=$(git ls-remote --heads origin "refs/heads/$branch")
if [[ -n $remote ]]; then
  git fetch --quiet --no-tags origin "refs/heads/$branch"
  [[ $(git show -s --format='%P %T' FETCH_HEAD) == "$base $tip $tree" ]] ||
    stop "The existing branch $branch has diverged. Inspect it manually."
else
  commit=$(git -c user.name='github-actions[bot]' -c user.email='41898282+github-actions[bot]@users.noreply.github.com' \
    commit-tree "$tree" -p "$base" -p "$tip" -m "Merge Mux upstream ${tip:0:12} for review")
  git push origin "$commit:refs/heads/$branch"
fi

url=$(gh api "repos/$repo/pulls" -f base=main -f head="$branch" \
  -f title="Sync Mux upstream through ${tip:0:12}" \
  -f body="Review [Mux main](https://github.com/muxinc/Mux-React-Native-Player/commit/$tip) against fork $base. Approve the read-only PR checks if prompted. Verify the native builds and XR behavior before merging. Use **Create a merge commit** to preserve upstream ancestry." \
  --jq '.html_url') || stop "Review branch $branch is ready. Verify Actions PR creation permissions and rerun, or open the PR manually."
report "Opened $url"
