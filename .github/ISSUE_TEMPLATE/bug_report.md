---
name: Bug report
about: The printer does not print, prints wrongly, or the installer fails
title: ""
labels: bug
assignees: ""
---

**What happened** (and what you expected)

**Setup**

- macOS version (`sw_vers`):
- Mac model (Apple menu > About This Mac, or `sysctl -n machdep.cpu.brand_string`):
- Installed from: signed .pkg from a Release / built from source (commit or tag):
- Printer connected: USB (other connections are not supported)

**What you printed**

- [ ] Single-sided (recto)
- [ ] Manual duplex (recto-verso) - this has not been verified on real paper yet, so every report is useful, working or not
- Page size and number of pages:

**Diagnostic output**

Run this from a clone of the repository. It only reads, never prints, and masks the printer serial number, your user name and personal paths by default:

```sh
packaging/diagnostic.sh
```

<details>
<summary>Paste the output here</summary>

```
```

</details>

Do not use `--complet`: it turns the masking off.

**Anything else** (the installer's exit code and message if it failed, what the printer's LEDs show, `lpstat -p HP_LaserJet_Pro_M12w_natif`)
