# Alternatives considered

| Tool | What it is | Why not |
|---|---|---|
| `dconf dump` / `dconf load` | Raw INI dump of dconf paths | No dry-run, no per-key diff report, easy to overwrite unrelated keys or drift between machines. |
| Home Manager / Nix | Full declarative user environment (`dconf.settings`) | Requires installing and learning Nix; far more than needed for a handful of desktop defaults. |
| Ansible (`community.general.dconf`) | Configuration management playbooks | Requires Python, Ansible and a playbook repo to maintain. |
| Shell script running `gsettings set` | Ad-hoc dotfiles script | No dry-run, no read-back verification, no structured change report, silent drift. |

Why lnxmaster exists: zero learning and zero config, just like
[macmaster](https://github.com/matti/macmaster). Run one command on a fresh Linux desktop, get the
settings, see exactly what changed, and inspect first with `--dry-run`.
