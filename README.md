<p align="center"><img src="icon/icon.svg" width="96" alt=""></p>
<h1 align="center">Walkabout</h1>
<p align="center">The Zed editor, plus guided walkthroughs of pull requests. It follows every Zed release by itself.</p>

A walkthrough splits a pull request into short pieces. The real diff is on the left, a few lines of
plain pseudo-code on the right, and moving through one side lights up the matching lines on the other.

## Install

On a Mac with Apple silicon:

```bash
curl -fsSL https://raw.githubusercontent.com/pedrossdemelo/walkabout/main/install.sh | bash
```

After that it updates itself. It uses the settings, keys and extensions of your normal Zed, and has its
own windows and history, so both can be open at the same time.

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
- API keys that you enter in the app are kept in a file in its settings folder, not in the keychain.
- Nothing is sent to Zed as usage data unless you turn it on.

## Working on it

```bash
git clone --depth 1 --branch v1.33.0 https://github.com/zed-industries/zed
python3 apply.py zed
cd zed && cargo test -p pr_walkthrough
```

`bundle.sh` makes the app and `smoke-test.sh` tries it.

## License

[GPL-3.0](LICENSE), like Zed. Walkabout is a modified version of [Zed](https://github.com/zed-industries/zed)
and is not made, endorsed or supported by Zed Industries. Please report problems
[here](https://github.com/pedrossdemelo/walkabout/issues), not there.
