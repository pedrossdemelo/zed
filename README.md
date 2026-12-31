# Zed, with pull request walkthroughs

[Zed](https://zed.dev) with one feature patched in: a pull request split into short pieces, with the real
diff on the left and a few lines of plain pseudo-code on the right. Moving through one side lights up the
matching lines on the other. Everything else is Zed, and it follows every Zed release by itself.

This is an unofficial fork. Zed Industries doesn't make or support it, so please report problems
[here](https://github.com/pedrossdemelo/zed/issues), not there.

## Install

On a Mac with Apple silicon, with Zed closed:

```bash
curl -fsSL https://raw.githubusercontent.com/pedrossdemelo/zed/main/install.sh | bash
```

It takes the place of the normal Zed, which goes to the Trash, and keeps your settings, extensions and open
projects. To go back, install Zed from [zed.dev](https://zed.dev/download) again.

Try it with `pr walkthrough: open example` in the command palette. To make walkthroughs of your own pull
requests, use the [Claude Code skill](https://github.com/pedrossdemelo/pr-walkthrough-vscode#readme).

## How it stays up to date

Every six hours [a workflow](.github/workflows/build.yml) looks for a new stable Zed. If there is one, it

1. adds [one module](crates/pr_walkthrough) and [a few small edits](apply.py) to Zed's source,
2. runs the tests, which follow every link of the example in both directions,
3. builds the app, starts it, opens a piece, and checks what is on screen,
4. and only then releases it. Then it installs the release before, and checks that it updates itself.

The app checks for a release every hour, installs it in the background, and uses it after a restart. If a
step fails, nothing is released: the app you have keeps working, and an issue says what has to be adapted.
[Another workflow](.github/workflows/early-warning.yml) tries the preview of the next Zed a week ahead.
Deleting a bad release brings everyone back to the one before within an hour.
Keep its tag: that is how the workflow knows not to build the same thing again.

## Good to know

- The app is not notarized by Apple. The installer above is not affected. A disk image that you download
  with a browser has to be allowed under System Settings, Privacy & Security.
- Sign in to your Zed account and enter your API keys once more: this app keeps them in a file in its settings
  folder, not in the keychain.
- Nothing is sent to Zed as usage data unless you turn it on.
- `brew upgrade` leaves it alone, but `brew upgrade --greedy` and `brew upgrade zed` put the official one back.

## Working on it

```bash
git clone --depth 1 --branch v1.33.0 https://github.com/zed-industries/zed zed-source
python3 apply.py zed-source
cd zed-source && cargo test -p pr_walkthrough
```

`bundle.sh` makes the app and `smoke-test.sh` tries it.

## License

[GPL-3.0](LICENSE), like Zed.
