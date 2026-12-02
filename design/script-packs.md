# Script packs: installing Lua scripts from a git host

Status: design, for review. Nothing here is built yet, except the classes repo (see [Moving the classes out](#moving-the-classes-out-of-silvermere-lua)).

## Why

Lua scripts add classes, items, loot and more without changing silvermere's Rust. Today a sysop installs them by copying `.lua` files into `scripts/`. This design adds **packs**: script folders a sysop installs, updates and removes with one command, straight from GitHub, GitLab, Bitbucket, a self-hosted Gitea or Forgejo, or any archive link.

It also lets content live outside silvermere. The War Mage and the Armsman live in a repo of their own, [silvermere-modules](https://github.com/jyurkiw/silvermere-modules), so silvermere itself carries only the engine and the scripting API.

## smm: the Silvermere Module Manager

Packs are managed by a program of their own, **smm** (`smm` on Linux and macOS, `smm.exe` on Windows), not by the `silvermere` server binary.

- **In the family.** smm is a second binary crate, `bin/smm`, in this workspace. It uses the workspace's dependencies (clap, ureq, figment, toml, toml_edit, sha2, serde, anyhow, tokio) and its crates:
  - `silvermere-script`, for loading and checking scripts, and the script API version;
  - `silvermere-db`, to read the world's names and its characters.

  It's built from the same commit as the server, so the two always agree on the script API and on what a check means.
- **Why not `silvermere scripts install`?** The server binary stays about running the game, and the networking, archives and forge APIs stay out of it. silvermere changes as little as possible, which keeps the work easy to offer upstream.
- **Shipped together.** Release archives and the Docker image carry `smm` beside `silvermere`, built by the same release job with `--bin smm` added.
- **What silvermere itself needs:** two things, both in `silvermere-script`, so smm and the server share them:
  - pack-scoped names in `ids.lock` (see [Names and numbers](#names-and-numbers));
  - a script API version constant that both binaries read.

  The server already loads every `*.lua` file under `scripts.dir`, so `scripts/packs/<name>/` needs no new loading code. `silvermere scripts check` stays as it is.
- **Shared code moves down a level.** What `silvermere scripts check` does today lives in `bin/silvermere`. Running the scripts' definitions over a set of stock names moves into `silvermere-script`. Reading the stock names from a database moves into `silvermere-db`. Both binaries call them, so there's one check.

## Packs

A pack is a folder of Lua scripts with a manifest, `pack.toml`, at its top:

```toml
name = "armsman"
version = "1.2.0"
description = "The Armsman: tactics and maneuvers"
requires = ">=1"               # the silvermere script API version it needs
depends = ["armsman-weapons"]  # other packs it needs (optional)
```

- **Layout is the author's choice.** A repo can be one pack (the manifest at its root), or hold many in folders, monorepo style. The source names the folder, so smm doesn't care which.
- **`requires`** is a script API version. silvermere bumps it when a hook or API call changes in a way that breaks scripts. A pack that needs a newer API is refused, with the version it needs.
- **`depends`** names other packs by `name`. `smm install` fetches them from the same repo first, then from any source the manifest gives:
  ```toml
  depends = [{ name = "weapons", source = "jyurkiw/silvermere-modules:weapons@v1" }]
  ```

## Naming a source

```
[host/]owner/repo[:folder][@ref]
```

| Source | Where it comes from |
|---|---|
| `jyurkiw/silvermere-modules:armsman@v1.2.0` | the default host (GitHub unless configured) |
| `gitlab.com/jyurkiw/classes:armsman` | GitLab |
| `bitbucket.org/jyurkiw/classes` | Bitbucket |
| `pi.lan:3000/jeff/classes:war-mage@v2` | a self-hosted Gitea |
| `192.168.1.50:3000/jeff/classes` | the same, by IP address |
| `pi/jeff/classes` | a host named in smm.toml (below) |
| `http://gitea/jeff/classes` | a bare hostname, as a full URL |
| `https://example.com/packs/armsman-1.2.tar.gz` | a direct archive link: no tags, no `@` |

- **The host:** the first part is a host when it has a dot or a port, is an IP address or `localhost`, or is a name configured under `[hosts]` in smm.toml. Otherwise it's an owner on the default host. Go's module paths use the same rule.
- **`:folder`:** the folder in the repo that holds `pack.toml`, which may be nested (`classes:packs/war-mage`). A separate mark is needed because GitLab's nested groups (`group/subgroup/repo`) make a single `/` ambiguous. With no folder, the pack is the repo's root.
- **Colons:** a colon in the host part, before the first `/`, is a port (`pi.lan:3000`); one in `http://` or `https://` is the scheme's. The first colon after the repo path starts the folder: `pi.lan:3000/jeff/classes:war-mage@v2`. Git itself writes a path inside a commit the same way, `git show v1.2.0:armsman/pack.toml`.
- **`@ref`:** a tag, branch or commit. With none:
  - **Tags:** the newest release tag, by version order, or the newest by date when the tags aren't versions.
  - **No tags:** the head of the repo's default branch (usually `main`), pinned to that commit like any other install. `smm update` moves it to the branch's new head.

## Forges

| Kind | Archive | Tags |
|---|---|---|
| GitHub | `/{owner}/{repo}/archive/{ref}.tar.gz` | `api.github.com/repos/{owner}/{repo}/tags` |
| Gitea / Forgejo | `/{owner}/{repo}/archive/{ref}.tar.gz` | `/api/v1/repos/{owner}/{repo}/tags` |
| GitLab | `/{path}/-/archive/{ref}/{repo}-{ref}.tar.gz` | `/api/v4/projects/{path}/repository/tags` |
| Bitbucket | `/{owner}/{repo}/get/{ref}.tar.gz` | `api.bitbucket.org/2.0/repositories/{owner}/{repo}/refs/tags` |

- **Known hosts:** `github.com`, `gitlab.com` and `bitbucket.org`.
- **Other hosts:** smm asks once, trying `/api/v1/version` (Gitea and Forgejo) and `/api/v4/version` (GitLab), and records the kind in the lock file. smm.toml can state the kind instead.
- **Archive links:** a source ending `.tar.gz` or `.tgz` is downloaded as it is. There are no tags, so `smm update` only re-downloads it and compares checksums.
- **Downloads:** over HTTP(S) with `ureq`, the client the workspace already uses. No `git` is needed on the server.
- **Unpacking:** `.tar.gz` needs `flate2` and `tar`, the only dependencies smm adds to the workspace. Both are pure Rust and must pass `cargo deny`. Every forge above serves `.tar.gz`, so zip support isn't needed.

## Settings

smm reads two files:

- **silvermere.toml**, found the way `silvermere` finds it (`--config`, then `./silvermere.toml`, then `<data-dir>/silvermere.toml`, with the same `SILVERMERE_` environment variables). smm takes only `scripts.dir`, where packs go, and `database.url`, the world to check against. It never writes this file.
- **smm.toml**, beside silvermere.toml, for smm's own settings. silvermere never reads it, so the server's config, `config show` and its docs don't change:

```toml
default_host = "https://github.com"   # owner/repo with no host comes from here

[hosts.pi]                            # lets `pi/jeff/classes` name this host
url = "http://192.168.1.50:3000"
kind = "gitea"                        # optional; asked from the server when left out
token_env = "PI_GITEA_TOKEN"          # optional: the variable holding a token, for private repos
```

- **Tokens** come from the environment variable a host names, never from the file. GitHub falls back to `GITHUB_TOKEN`, GitLab to `GITLAB_TOKEN`.
- **HTTP and HTTPS** both work, for any host. A source or a configured `url` written with `http://` or `https://` uses that scheme. A host given without one (`pi.lan:3000/jeff/classes`) uses `https://`, with no quiet fall-back to `http://`, so an attacker can't downgrade the connection. Write `http://` (or configure the host) to use it.
- **HTTP warning:** a download over plain `http://` prints a warning naming the host. The lock file's checksum still has to match on every reinstall.

## Commands

```bash
smm install SOURCE     # fetch, check, keep
smm list               # installed packs: version, source, commit
smm update [NAME]      # one pack, or all, to the newest tag (or the ref given)
smm remove NAME
smm check              # every script, packs included, and each pack against packs.lock
```

All take `--config` and `--data-dir` as `silvermere` does.

**`smm install`:**
1. Resolves the source to a commit: a tag or branch is looked up, and a commit is taken as given.
2. Downloads the archive and reads `pack.toml` from the folder, then does the same for each `depends`.
3. Unpacks into `scripts/packs/<name>/`.
4. Runs the check `silvermere scripts check` runs (the same code), against the world's names. A pack that fails to load, needs a newer API, or clashes with an installed pack is removed again, and nothing changes.
5. Records the pack in `scripts/packs.lock`.

**`smm update`:**
1. Shows the version change and the files added, changed and removed.
2. Asks before applying (`--yes` to skip), then checks as `install` does.
3. A failed check puts the old version back.

**`smm remove`:**
1. Refuses while characters have the pack's classes or carry its items, and names them. smm reads them from the database with `silvermere-db`.
2. `--force` removes the pack anyway, and those characters keep numbers that point at nothing.
3. Its numbers stay in `ids.lock`, so a reinstall gets the same ones.

**`smm check`:** runs the scripts check, and compares each pack's folder with its checksum in `packs.lock`, reporting a pack edited by hand.

The server loads packs at start, and on an admin reload. smm never talks to a running server: install while it's stopped, or install and then reload.

## The lock file

`scripts/packs.lock` records exactly what's installed:

```toml
[[pack]]
name = "armsman"
version = "1.2.0"
source = "https://github.com/jyurkiw/silvermere-modules:armsman"
ref = "v1.2.0"
commit = "5acae41..."
kind = "github"
sha256 = "..."   # of the unpacked folder
```

- **The full URL** is kept, not the short source. Changing `default_host` later doesn't move an installed pack.
- **The checksum:** `smm check` compares each folder with it. A second server installing from the same lock file gets the same bytes. The server itself doesn't read `packs.lock`; it loads whatever is in `scripts/`.
- **Commit to version control:** keep `packs.lock` and `ids.lock` with the server's config.

## Names and numbers

A character stores their class and items by number, so numbers must stay put. `ids.lock` keeps doing that:

- **Pack names:** a pack's names belong to the pack. `sm.id.class('armsman')` in the `armsman` pack is `armsman:armsman` in `ids.lock`, so two packs can each have a `throwing_dagger`. A pack refers to another's records with the full name, `sm.id.item('weapons:mjolnir')`. A script's pack is the folder it's in under `scripts/packs/`. The server and smm both work this out in `silvermere-script`, so they agree.
- **Loose scripts:** files directly under `scripts/`, not in a pack, keep their bare names, as today.
- **Moving into a pack:** a name already in `ids.lock` from before packs (for example `class armsman = 21`) is taken over by the pack with the same name the first time it's installed. Characters keep their class.

## Safety

- **The sandbox:** packs run in the same sandbox as any script (no files, network or OS, budgets). A pack can harm the game, not the machine.
- **Your own choice:** installing still runs someone else's game logic, so nothing installs or updates on its own. A pack is pinned to a commit, and only `smm update` moves it.
- **What's unpacked:** only `.lua` files, `pack.toml`, and text files (README, LICENSE). Anything else in the folder is left out, and a path that would land outside `scripts/packs/<name>/` stops the install.

## Moving the classes out of silvermere-lua

Done. The War Mage, the Armsman and the Armsman's weapons live in [silvermere-modules](https://github.com/jyurkiw/silvermere-modules), laid out as packs, each with its tests. A test crate there runs them against this repo's engine and the fixtures `silvermere-testkit` shares. This repo keeps the engine, the scripting API and generic hook tests.

## Order of work

1. **Shared pieces:** the check and the stock-names read move into `silvermere-script` and `silvermere-db`; `silvermere scripts check` uses them, unchanged in behaviour. The script API version constant.
2. **The pack format:** `pack.toml`, pack-scoped names in `ids.lock`.
3. **`bin/smm` with `install`, `list` and `check`:** settings, sources, the four forges, unpacking, the lock file, the check and roll-back. The release job and Docker image build and ship `smm`.
4. **`smm update` and `smm remove`:** the diff and the character checks.

## Decisions

Settled:

- **smm, not the server:** pack management is its own binary, `smm`, in this workspace, with the workspace's dependencies plus `flate2` and `tar`. Its settings are in `smm.toml`; it reads only `scripts.dir` and `database.url` from silvermere.toml.
- **HTTP and HTTPS** both work for any host (see [Settings](#settings)).
- **`:`** separates the folder in a repo.
- **No `@ref`:** the newest release tag, or the default branch's head when the repo has no tags.
- **Registries come later.** A registry is a list of known packs, so `smm install armsman` works with no source. When they're built, smm.toml takes a list of them, searched in order, not a single one:
  ```toml
  registries = ["http://pi.lan:3000/jeff/registry", "https://github.com/jyurkiw/silvermere-registry"]
  ```
  The first registry that knows the name wins, and `install` says which one it used. Until then, every install names its source.
