# A project in a sandbox: `osmund-headless dev`

```bash
osmund-headless dev ~/code/shop                      # a shell
osmund-headless dev ~/code/shop -- claude            # an agent
osmund-headless dev ~/code/shop --allow docs.rs      # one more site
osmund-headless dev ~/code/shop --only github.com    # only this one
osmund-headless dev ~/code/shop --offline -- cargo test
```

No Docker, no container image and no daemon: one Rust program, `bubblewrap` and the kernel. It
starts in a fraction of a second and nothing is left when it ends.

## What a program inside gets

| | |
| --- | --- |
| **Files** | The project, to change. A home folder of its own, kept between runs and not shared between projects. The system and your Rust and Bun toolchains, to read. Your real home folder is not there. |
| **Internet** | None directly. A proxy outside lets through the usual code, package and AI sites and what you `--allow`. It looks at the address a name leads to, and never reaches this computer, the local network, Tailscale or a cloud's metadata service. |
| **Environment** | Nothing of yours. API keys in your shell stay outside. |
| **Kernel** | No new namespaces, mounts, keyrings, BPF, io_uring or typing into the terminal outside. |
| **Limits** | 8 GB of memory (`--memory-mb`) and 4096 processes, when systemd runs for you. |

An agent signs in once per project, inside. Your own login is not lent to it.

**Files your tools run by themselves** are read-only inside: git hooks and settings, `.vscode`, `.idea`,
`.envrc`, `.husky`, `.cargo`, `.mcp.json`, and Claude, Codex and Cursor settings. If the project had none
and one appears, it is named when the sandbox ends. Look at it before you open the project outside.

## What it does not stop

- **The project itself is not protected from what you run in it.** Keep it in git and pushed.
- **Secrets in the project**, such as `.env`, can be read inside and sent to an allowed site. GitHub is one. Use `--only` or `--offline` when that matters.
- **Code you later run outside** (`make`, `npm start`, a build script) runs as you. Read changes first.
- **A fault in the Linux kernel** can break any sandbox that shares it. For code you believe is hostile, use a virtual machine.
- git over SSH and Docker commands don't work inside. Use git over HTTPS.
- In a git worktree git itself doesn't work, because its real folder lies outside the project.

## Checking it

`os/headless/scripts/test-dev-sandbox.sh <binary>` attacks it from the inside, with a made-up home folder and
secrets, and runs in CI.

The approach (bubblewrap, no network but a filtering proxy on a Unix socket, a call filter, guarded settings)
follows what Anthropic published about its
[sandbox-runtime](https://github.com/anthropics/sandbox-runtime). None of its code is used.
