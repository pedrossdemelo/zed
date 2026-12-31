#!/usr/bin/env python3
"""Adds the walkthrough module to a checkout of Zed. usage: apply.py ZED_FOLDER

The module is a crate of its own. What Zed itself needs to know about it is listed in EDITS: each one
is found by the code around it, not by line number, and a missing one stops everything with its name.
"""
import argparse
import pathlib
import re
import shutil
import sys

HERE = pathlib.Path(__file__).resolve().parent
REPO = "https://github.com/pedrossdemelo/zed"
FEED = f"{REPO}/releases/latest/download"

# (what it is for, file, what to find, what to put there: \g<0> is what was found)
EDITS = [
    ("the module is part of the build", "Cargo.toml",
     r'^members = \[\n', '\\g<0>    "crates/pr_walkthrough",\n'),
    ("other crates can use the module", "Cargo.toml",
     r'^\[workspace\.dependencies\]\n', '\\g<0>pr_walkthrough = { path = "crates/pr_walkthrough" }\n'),
    ("the app uses the module", "crates/zed/Cargo.toml",
     r'^\[dependencies\]\n', '\\g<0>pr_walkthrough.workspace = true\n'),
    ("the module starts with the app", "crates/zed/src/main.rs",
     r'^( +)project_panel::init\(cx\);\n', '\\g<1>pr_walkthrough::init(cx);\n\\g<0>'),
    ("labels can have a colour", "crates/editor/src/inlays.rs",
     r'pub\(crate\) fn highlight_inlays\(', 'pub fn highlight_inlays('),
    ("labels have a highlight of their own", "crates/editor/src/display_map.rs",
     r'(pub enum HighlightKey \{(?:\n(?!\}).*)*)\n\}', '\\g<1>\n    WalkthroughLabel(usize),\n}'),
    ("the language server of the extension draws nothing twice", "assets/settings/default.json",
     r'^  "lsp": \{\n', '''\\g<0>    // Walkthroughs are built in, which draw these themselves.
    "pr-walkthrough-lsp": {
      "initialization_options": { "highlight": false, "lenses": false, "line_numbers": false },
    },
'''),
    # It is built as Zed's "Dev" channel, which can sign itself and tells two builds of one version apart.
    # The next three make that look like the normal Zed.
    ("the app is called Zed", "crates/release_channel/src/lib.rs",
     r'ReleaseChannel::Dev => "Zed Dev"', 'ReleaseChannel::Dev => "Zed"'),
    ("windows and history are the ones of the normal Zed", "crates/db/src/db.rs",
     r'^        self\.dev_name\(\)\n', '''        match self {
            ReleaseChannel::Dev => ReleaseChannel::Stable.dev_name(),
            channel => channel.dev_name(),
        }
'''),
    ("the icon is the one of the normal Zed", "crates/zed/src/zed.rs",
     r'resources/app-icon-dev\.png', 'resources/app-icon.png'),
    ("the app looks for updates", "crates/release_channel/src/lib.rs",
     r'!matches!\(self, ReleaseChannel::Dev\)', 'true'),
    # Every release has an id of its own, and the newest release wins. Taking a bad one back is enough
    # to bring everyone back to the one before.
    ("updates are told apart by their id", "crates/auto_update/src/auto_update.rs",
     r'^( +)ReleaseChannel::Nightly => \{\n( +let should_download)',
     '\\g<1>ReleaseChannel::Nightly | ReleaseChannel::Dev => {\n\\g<2>'),
    ("updates come from this project", "crates/auto_update/src/auto_update.rs",
     r'^        let \(system_id, metrics_id, is_staff\) = ', f"""        if release_channel == ReleaseChannel::Dev && asset == "zed" {{
            let url = format!("{FEED}/{{os}}-{{arch}}.json");
            let http_client = client.http_client();
            let mut response = http_client.get(&url, Default::default(), true).await?;
            anyhow::ensure!(response.status().is_success(), "no release at {{url}}");
            let mut body = Vec::new();
            response.body_mut().read_to_end(&mut body).await?;
            return serde_json::from_slice(&body).context("reading the newest release");
        }}
        // The rest is unchanged, so remote servers can be the official ones of the same version.
        let release_channel = match release_channel {{
            ReleaseChannel::Dev => ReleaseChannel::Stable,
            other => other,
        }};

\\g<0>"""),
]

# Nice to have: the build goes on without these.
OPTIONAL = [
    ("release notes are the ones of this project", "crates/auto_update/src/auto_update.rs",
     r'https://github.com/zed-industries/zed/commits/main/', f'{REPO}/releases/latest'),
    ("no menu item for people who work on Zed", "crates/zed/src/zed/app_menus.rs",
     r'if ReleaseChannel::try_global\(cx\) == Some\(ReleaseChannel::Dev\)', 'if ReleaseChannel::try_global(cx) == Some(ReleaseChannel::Nightly)'),
    ("the history is not offered as one of another Zed", "crates/agent_ui/src/thread_import.rs",
     r'^( +)&& \*channel != ReleaseChannel::Dev\n', '\\g<0>\\g<1>// The history of Stable is the one in use here.\n\\g<1>&& (current_channel, *channel) != (ReleaseChannel::Dev, ReleaseChannel::Stable)\n'),
    ("settings for the normal Zed count here", "crates/settings/src/settings.rs",
     r'\.get_by_key\(release_channel::RELEASE_CHANNEL\.dev_name\(\)\)', """.get_by_key(match *release_channel::RELEASE_CHANNEL {
                release_channel::ReleaseChannel::Dev => release_channel::ReleaseChannel::Stable.dev_name(),
                channel => channel.dev_name(),
            })"""),
    ("no usage data goes to Zed", "assets/settings/default.json",
     r'("telemetry": \{\n(?: +//.*\n)* +"diagnostics": )true(,\n(?: +//.*\n)* +"metrics": )true', '\\g<1>false\\g<2>false'),
] + [
    edit
    for transport in ("ssh", "docker")
    for edit in (
        (f"remote servers of this version are found ({transport})", f"crates/remote/src/transport/{transport}.rs",
         r'ReleaseChannel::Dev => "build"\.to_string\(\)', 'ReleaseChannel::Dev => version.to_string()'),
        (f"remote servers are downloaded ({transport})", f"crates/remote/src/transport/{transport}.rs",
         r'ReleaseChannel::Dev => \{\s+anyhow::bail!\((?:[^()]|\([^()]*\))*\)\s+\}',
         'ReleaseChannel::Dev => anyhow::Ok(Some(AppVersion::global(cx))),'),
    )
]


def edit(root: pathlib.Path, file: str, find: str, put: str) -> bool:
    path = root / file
    text = path.read_text() if path.exists() else ""
    if len(re.findall(find, text, re.M)) != 1:
        return False
    path.write_text(re.sub(find, put, text, flags=re.M))
    return True


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("zed", type=pathlib.Path)
    zed = parser.parse_args().zed
    if (zed / "crates/pr_walkthrough").exists():
        sys.exit("already applied")
    for why, file, find, put in EDITS:
        if not edit(zed, file, find, put):
            sys.exit(f"Zed changed, so this has to be adapted: {why}\n  in {file}, looked for {find}")
    skipped = [why for why, file, find, put in OPTIONAL if not edit(zed, file, find, put)]
    shutil.copytree(HERE / "crates/pr_walkthrough", zed / "crates/pr_walkthrough", symlinks=True)
    (zed / "crates/pr_walkthrough/LICENSE-GPL").symlink_to("../../LICENSE-GPL")
    print(f"added the module and {len(EDITS)} edits")
    for why in skipped:
        print(f"left out: {why}")


if __name__ == "__main__":
    main()
