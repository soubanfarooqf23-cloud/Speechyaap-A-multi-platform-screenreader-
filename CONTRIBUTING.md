# Help build Speechyaap

Thank you for helping! This page shows how we work together. It is short on purpose.

## The branches

| Branch | What it is for |
|---|---|
| `main` | The stable code. Releases are made from here. |
| `develop` | The newest work. **Start here.** |
| `feature/...` | One new feature, for example `feature/new-voice` |
| `fix/...` | One bug fix, for example `fix/safari-links` |

Nobody works directly on `main`. Changes go `feature/...` or `fix/...` → `develop` → `main`.

## Make a change

If you are not on the team, first press **Fork** on GitHub and clone your fork.

```sh
git switch develop
git pull
git switch -c feature/my-idea

# ...make your change, then check it:
cargo test --workspace
cargo clippy --workspace -- -D warnings

git add -p
git commit -m "Say what you changed"
git push -u origin feature/my-idea
```

Then open a pull request into **`develop`**. The tests run by themselves on Mac, Windows and Linux.

## What you need

- [Rust](https://rustup.rs) (the stable version)
- On Debian or Ubuntu: `sudo apt install libasound2-dev pkg-config`
- On Windows: the Visual Studio C++ build tools

## Good to know

- Keep each pull request small, with one idea in it.
- Add a test when you fix a bug.
- Every feature must work with the keyboard alone and must be spoken.
- Say which system and apps you tested. "Not tested on Windows" is a fine thing to write.
- Never commit passwords, API keys or private logs.

## Make a release (for maintainers)

1. On `develop`, change `version` in `Cargo.toml` and the two version values in
   `packaging/macos/Info.plist`. Run `cargo check` to update `Cargo.lock`.
2. Write the notes in `docs/releases/vX.Y.Z.md`.
3. Merge `develop` into `main` with a pull request.
4. Tag it:

   ```sh
   git switch main && git pull
   git tag vX.Y.Z
   git push origin vX.Y.Z
   ```

5. GitHub builds and tests every package, then makes a **draft** release. Check it and press
   **Publish**. The download page always points to the newest published release.

Do not upload packages built on your own computer. They can contain your name, email and folder names.
