#!/usr/bin/env bash
# Integration test with real Git and a local stub for the PR endpoints.
set -euo pipefail
script="$(cd "$(dirname "$0")" && pwd)/sync-mux.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
export GITHUB_REPOSITORY=mikevocalz/mux-react-native-player GITHUB_REF=refs/heads/main
export GITHUB_STEP_SUMMARY="$tmp/summary" PATH="$tmp:$PATH" GIT_CONFIG_GLOBAL=/dev/null
export GIT_ALLOW_PROTOCOL=file
git init -qb main
git config user.name Test
git config user.email test@example.invalid
git config "url.$tmp/upstream.insteadOf" https://github.com/muxinc/Mux-React-Native-Player.git
git clone -q --bare . upstream
git clone -q --bare . fork
git remote add origin "$tmp/fork"
cat > gh <<'STUB'
#!/usr/bin/env bash
set -eu
case "$*" in
  *state=open*) if [[ -f pending ]]; then cat pending; fi ;;
  *state=closed*) if [[ -f closed ]]; then cat closed; fi ;;
  *-f\ base=main*) [[ ! -f reject ]] || exit 1; echo 'PR #1' | tee pending ;;
  *) exit 2 ;;
esac
STUB
chmod +x gh
sync_test() { bash "$script"; }
expect_error() {
  if sync_test > result.log; then cat result.log; echo "Expected failure" >&2; exit 1; fi
  grep -q "$1" "$tmp/summary"
}
echo original > video
git add video
git commit -qm start
git push -q upstream main
git push -q origin main
sync_test
grep -q 'All upstream commits' summary
git switch -qc feature
echo local > spatial
git add spatial
git commit -qm fork
git push -q origin HEAD:main
base=$(git rev-parse HEAD)
git switch -q main
echo patch > video
git commit -qam update
git push -q upstream main
tip=$(git rev-parse HEAD)
branch=refs/heads/sync/mux-$tip
touch reject
expect_error 'permissions'
first=$(git -C fork rev-parse "$branch")
rm reject
sync_test
[[ $(git -C fork rev-parse "$branch") == "$first" ]]
[[ $(git -C fork show -s --format='%P' "$first") == "$base $tip" ]]
[[ $(git -C fork show "$first:video") == patch && $(git -C fork show "$first:spatial") == local ]]
sync_test
grep -q 'Pending review' summary
mv pending closed
expect_error 'closed without preserving'
rm closed
git -C fork update-ref refs/heads/main "$first"
sync_test
mkdir -p .github/workflows
touch .github/workflows/must-review.yml
git add .github
git commit -qm workflow
git push -q upstream main
expect_error 'changes Actions workflows'
echo incoming > spatial
git add spatial
git commit -qm conflict
git push -q upstream main
expect_error 'Merge conflict'
[[ $(git -C fork rev-parse main) == "$first" && $(git -C fork branch --list 'sync/*' | wc -l) -eq 1 ]]
echo 'Mux sync tests passed'
