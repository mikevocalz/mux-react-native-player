# Keeping the spatial player current

Enable Actions on the fork and enable **Allow GitHub Actions to create and approve pull requests** in Settings → Actions → General. The automation only creates pull requests. It never approves them, merges them, or writes to main. Keep merge commits enabled.

After these files reach main, **Review Mux upstream** runs daily at 11:17 UTC or from Run workflow on main. It compares main against the full history of [Mux main](https://github.com/muxinc/Mux-React-Native-Player/tree/main), including fixes between releases. It prepares one review branch at a time. New changes wait until that review finishes. Actions can disable schedules on inactive forks, so check the latest run date if updates stop.

Review the diff before approving any pending Actions runs for a bot PR. Check the TV contract, Android debug and iOS simulator builds, and exercise XR playback with the intended renderer. Use **Create a merge commit** to preserve the upstream history. A new release in this fork still needs to be selected in consuming apps.

## Manual recovery

If the run reports a conflict or a workflow change, use a clean checkout with this fork as origin. Inspect the reported upstream commit and substitute its SHA below. The sync job never executes incoming code.

```sh
git fetch origin main
git fetch https://github.com/muxinc/Mux-React-Native-Player.git main
git switch -c sync/mux-manual origin/main
git merge --no-ff --no-commit <reported-upstream-sha>
```

Resolve conflicts, review staged files including workflow permissions, commit, and push the review branch. Open a PR into fork main. If an API error left an unmodified review branch behind, rerun the workflow after fixing permissions. Inspect any manually edited branch before proceeding. A closed review without a merge commit will require manual reconciliation.

Run `bash scripts/test-sync-mux.sh` on Linux with Git 2.38+ to exercise local repositories and simulated pull request responses. This test has no network access or GitHub credentials.
