# Release Checklist

Complete every item below before tagging a release (`git tag vX.Y.Z`):

1. **Bump & verify versions**
   - Run `npm run version:bump -- <X.Y.Z>`.
   - Run `npm install --package-lock-only` and `cargo check --manifest-path src-tauri/Cargo.toml`.
   - Run `npm run version:check` and confirm all three manifests match `<X.Y.Z>`.
2. **Finalize changelog**
   - Move items from `## [Unreleased]` into `## [<X.Y.Z>] - YYYY-MM-DD` in [CHANGELOG.md](../CHANGELOG.md) and review **Upgrade Notes**.
3. **Verify documentation & screenshots**
   - Run `npm run docs:check` to confirm zero broken relative links.
   - Confirm screenshots referenced in [README.md](../README.md) (`docs/img/*.png`) are captured and up to date.
4. **Run full CI checks locally**
   - `npm run lint`
   - `npm run typecheck`
   - `npm test`
   - `npm run build`
   - `cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`
5. **Run fixture-migration test**
   - Confirm `cargo test --manifest-path src-tauri/Cargo.toml v020_fixture_upgrades_non_destructively_for_db_and_settings` passes.
6. **Fresh-clone build & bundle verification**
   - Clone into a clean directory, run `npm ci && npm run tauri build`, and confirm `.deb`, `.rpm`, and `.AppImage` succeed.
   - Verify `sha256sum -c SHA256SUMS` and test `.deb` install/upgrade/uninstall (see [docs/packaging.md](packaging.md)).
7. **Tag & verify draft release**
   - Push commit and tag `git tag v<X.Y.Z> && git push origin v<X.Y.Z>`.
   - Confirm the `Release` GitHub Actions workflow (`ubuntu-22.04`) finishes green and produces a draft release with `.deb`, `.rpm`, `.AppImage`, `SHA256SUMS`, and `CHANGELOG.md` notes.
   - Review and publish the draft release on GitHub.
