# HP LaserJet native driver for Apple Silicon Macs

[![License: GPL-2.0-or-later](https://img.shields.io/badge/license-GPL--2.0--or--later-blue.svg)](LICENSE)
![Platform: macOS arm64](https://img.shields.io/badge/platform-macOS%20arm64-lightgrey.svg)
[![Donate with GitHub Sponsors](https://img.shields.io/badge/donate-GitHub%20Sponsors-ea4aaa?logo=githubsponsors&logoColor=white)](https://github.com/sponsors/atelier-sam)

**A native Apple Silicon (arm64) CUPS driver for the HP LaserJet Pro M11 / M12 / M13, the LaserJet Professional P1100 series
and the M1130 / M1210 multifunctions (printing only), over USB.**
English | [Français](README.fr.md) · Renamed twice, from `m12w-cups` then `hp-laserjet-pro-m11-m13-mac` (old links redirect).

Three families so far, one filter: **M11-M13** (M12w, M12a, M11w...), **P1100** (P1102, P1102w, P1104... P1109w) and
**M1130 / M1210** (M1132, M1212nf...). Only the M12w has been tried on paper; every other model is *untested, please report*.

HP's driver for this printer only ships x86_64 filters (`rastertozjs`, `usbink`), so it needs Rosetta. macOS 27 no longer
installs Rosetta by default and macOS 28 drops it altogether, which is when the M12w stops printing on a Mac.
This driver replaces just that one filter (raster to ZjStream) with a native arm64 one; page rendering and USB transport stay
Apple's.

## Who this is for

- You own an **HP LaserJet Pro M12w**, or one of the other models listed below (all untested), connected **by USB**.
  Wi-Fi/AirPrint use is not covered here.
- You have a **Mac with Apple silicon** running **macOS 27 or later**. The filter is built with a macOS 27.0 deployment floor
  and has been measured on macOS 27.2 only (Apple M4, plus a macOS 27.2 VM for the Gatekeeper tests). It is not built or tested for macOS 26 or earlier.

## Supported printers

35 models, one PPD each (its own name, `*Product` and IEEE 1284 ID, as HP lists them), so every model is found by name. The same
filter serves all of them: for each family it is byte for byte the one HP ships (same binary for the P1100 and M1130 / M1210 families as
for the M12w; see "Status" for the proof). **Only the M12w has been tried on a real printer.** For every other model, [tell us how it
went](https://github.com/atelier-sam/hp-laserjet-native-mac/issues/new?template=printer_compat.yml) (working or not): that report is what moves a model to "tested".

| Family | Models | Status |
|---|---|---|
| **M11 / M12 / M13** (USB `03f0:952a` for the "w" models, `03f0:942a` for the others) | M12w | **Tested**: single-sided printing verified on paper |
| | M12a, M11a, M13c, M11w, M13cw | Untested, please report |
| **P1100** (P1102 is `03f0:002a`, P1102w is `03f0:102a`) | P1102, P1104, P1106, P1107, P1108, P1109 | Untested, please report |
| | P1102w, P1104w, P1106w, P1107w, P1108w, P1109w | Untested, please report |
| **M1130 / M1210 multifunctions**, printing only (M1132 is `03f0:042a`, M1212nf is `03f0:052a`) | M1132, M1134, M1136, M1137, M1138, M1139 | Untested, please report |
| | M1212nf, M1213nf, M1214nfh, M1216nfh, M1217nfw, M1218nf, M1219nf, M1218nfs, M1218nfg, M1219nfs, M1219nfg | Untested, please report |

Where a USB ID is not listed, no source we could check gives it; the installer then recognises the model by the name its USB address
reports. On the multifunctions only **printing** is supported (no scanning, no fax). The "w" models of the P1100 and the Wi-Fi
M1217nfw are served over USB only here.

## Other HP LaserJet models

- **LaserJet Pro P1100 family** (P1102, P1102w...): this project now covers it too, with the same HP filter. If you would rather use
  a project made for that family, [Pawlash/p1100-macos-driver](https://github.com/Pawlash/p1100-macos-driver) (MIT) is a
  good alternative: it has been tested on a P1102, a P1109 (USB) and a P1109w (Wi-Fi), which is more than we can say here. Thanks to
  its author for the work and for showing the way for this family on Apple Silicon.
- **Models that use a different language or load firmware** (XQX models such as the P1005, P1006, P1505, LaserJet 1018 and 1020...)
  are out of scope here. On Linux, [foo2zjs](https://github.com/koenkooi/foo2zjs) covers many of them.

## Quick start

**One driver for all the families**: the installer detects which printer is plugged in and picks that model's own description; if none is plugged in, choose your model in System Settings › Printers & Scanners › Add › Use › Select Software: the list shows all 35 models, each under its own name and the suffix "(natif arm64)" ("HP LaserJet Pro M12w (natif arm64)", "HP LaserJet Professional P1102w (natif arm64)", "HP LaserJet Professional M1132 MFP (natif arm64)"...).

### 1. Download the signed installer (.pkg) from the latest Release

Grab the `.pkg` from **[the latest Release](https://github.com/atelier-sam/hp-laserjet-native-mac/releases/latest)** and open it, with the
printer plugged in by USB. It sets up the same native queue as the source install below (for your model: `HP_LaserJet_Pro_<model>_natif` for the M11-M13, `HP_LaserJet_Professional_<model>_natif` for the P1100 and M1130 / M1210, with `_MFP` in the name of a multifunction),
next to any existing HP queue (which is never modified). It also installs the diagnostic script (see "Reporting a problem"). Signed with Developer ID and notarized by Apple, so it opens without any Gatekeeper warning. If the printer isn't
plugged in, only the driver is installed: add the printer later in System Settings › Printers & Scanners, or run the package again.

### 2. Build from source

Requirements, all on the Mac itself:

- Xcode Command Line Tools (`xcode-select --install`): `make`, `cc` (which also builds the bundled JBIG-KIT), `python3`
- [rustup](https://rustup.rs), which installs the exact Rust toolchain pinned in `rust/rust-toolchain.toml` (1.99.1). The first
  `rustup show` needs the network once; the build itself runs `--frozen --offline` and has **no third-party crates**.
- The printer plugged in by USB (the installer reads the device address from the system)

```sh
git clone https://github.com/atelier-sam/hp-laserjet-native-mac.git && cd hp-laserjet-native-mac
(cd rust && rustup show)                # one-time: installs the pinned toolchain
make livre                              # builds build/livre/rastertom12w (arm64)
sudo packaging/install.sh --a-blanc     # dry run: checks everything, writes nothing
sudo packaging/install.sh               # installs the filter and creates the queue
```

Check it, then print a page (this is the only step that sends anything to the printer):

```sh
lpstat -p HP_LaserJet_Pro_M12w_natif
lp -d HP_LaserJet_Pro_M12w_natif -o PageSize=A4 some-file.pdf
```

To update after a macOS upgrade or a new version, run `make livre && sudo packaging/install.sh` again.

Building on the machine itself matters: a binary downloaded through a browser carries macOS's quarantine flag, and an
un-notarized filter with that flag is suspended by Gatekeeper. The installer refuses such a binary (exit 78) rather than hang.
No `cargo`? `make && sudo packaging/install.sh --binaire build/rastertom12w` installs the C reference filter instead.

Full details, options and troubleshooting: [docs/INSTALL.md](docs/INSTALL.md) (in French).

## Status: what is verified, and what is not

**Verified**

- Byte-identical output to HP's own filter on a frozen golden set of **375 cases** and on differential test benches: 309 for the
  M11-M13, 33 for the P1100 and 33 for the M1130 / M1210 (a full set on the PPD without "w", a short one on the PPD with "w"; plus 8 refusals
  that are deliberate). For the two newer families, HP's own filter was run under Rosetta with HP's own PPD of that family, and its output
  was frozen; the C and Rust filters reproduce it to the byte. The `rastertozjs` that Apple ships for the P1100 and for the M1130 / M1210
  carries the same `LC_UUID` as the M12w's: it is the same program, which is why the same cases come out identical.
- The filter runs under a real `cupsd` with no printer attached (`packaging/systeme/verifier.sh`).
- A real one-page, single-sided document printed through the native queue on a physical M12w (with the C filter).
- Printer states (paper out, door open, jam, ...) read back and mapped to CUPS states, measured on the real machine.
- It survives hostile input, and installs next to the HP queue without touching it.

**Not verified yet**

- **Manual duplex (two-sided) on real paper.** The tests cover it without a printer and match HP's stream, but no physical
  sheet has been flipped. An odd page count is a case where HP's filter crashes; here a trailing blank page is our own choice,
  with no HP reference. If you try duplex, please [open an issue](https://github.com/atelier-sam/hp-laserjet-native-mac/issues/new/choose) and tell us how it went.
- **The Rust filter that the installer ships by default** has not been tried on paper yet. It is proven byte-identical to the C
  filter, which is the reference and the fallback (see above).
- Only one printer and one Mac have been used, the author's: an M12w. **No P1100, M1130 or M1210 printer has been tried**, and no other M11-M13 model either: for those we only know that our filter produces what HP's does for the same input. Other Macs and macOS 27.x point releases are untested.
- Linux is only used for the test suite (Debian 12): the Rust targets pass; the C suite passes except one known check in
  `tests/unit/test_emit.c` (a `POLLHUP` case that Linux reports and macOS does not).

## Reporting a problem

Run the diagnostic first: it is read-only, prints nothing on your printer, hides your serial number, user name and machine name,
and puts a ready-to-paste block in your clipboard. Since v0.2.0 the `.pkg` installs it:

```sh
/Library/Printers/pilote-hp-m12w/diagnostic.sh --copier
```

From a clone, run `packaging/diagnostic.sh --copier`. With the v0.1.0 `.pkg`, which does not install the script, this one-liner
fetches it:

```sh
bash <(curl -fsSL https://raw.githubusercontent.com/atelier-sam/hp-laserjet-native-mac/main/packaging/diagnostic.sh) --copier
```

Then [open an issue](https://github.com/atelier-sam/hp-laserjet-native-mac/issues/new/choose) with the form that fits (bug report, "my printer
model works / doesn't work", feature request) and paste the block in **Diagnostic output**. Add `--capture` to also save what the
filter produces for a test pattern (never one of your documents), as a small file to attach.

## Uninstall

```sh
sudo /Library/Printers/pilote-hp-m12w/uninstall.sh
```

It removes the queue first, then only the files it installed, and tells you if anything else is left in the folder. It refuses
(exit 75) while jobs are pending: let them finish or `cancel -a HP_LaserJet_Pro_<model>_natif` first. Your original HP queue is left as it was.

## How it works

CUPS turns a PDF into raster with Apple's `cgpdftoraster`, then hands it to a filter that produces the printer's language, ZjStream
(JBIG-compressed pages in a small framing). `rastertom12w` is that filter, written in Rust (with the original C version kept as
a reference), plus a PPD and an installer that creates a *new* queue beside HP's. The installer has guard rails: it never edits the
HP queue (which it fingerprints before and after), refuses folders or queues that are not its own, and its uninstaller works
without the repository.

## Interoperability, and no affiliation with HP

The ZjStream format was worked out as a black box: the same raster is fed to HP's filter with one field changed at a time, and
the differences are read in the output. Only the table of printer status codes (PJL code to CUPS reason) was read, by static
analysis of HP's binary (disassembly and data tables, nothing executed), for interoperability. No HP code is used or copied,
only facts. The 12x12 dither tile, 3 thresholds and 2 bits per pixel, and the framing, are reproduced byte for byte
(`captures/`, `tests/golden/`).

What `captures/` holds is the *output* of HP's filter on test patterns generated for this project (a few pages of lines, gradients and
text drawn by our own scripts, never a document of anyone), kept as measurements so that a test can say "same bytes as HP". HP's own files
(its filters, its PPDs, its installer package) are **not** in this repository and are not redistributed; the P1100 and M1130 / M1210 captures
were made the same way as the M12w's, from HP's driver package as Apple publishes it.

This is an independent project, **not affiliated with, endorsed by, or supported by HP**. "HP" and "LaserJet" are trademarks of
their owner. The software comes with no warranty (see the license).

## Documentation

All of it is currently in French.

- [docs/INSTALL.md](docs/INSTALL.md): install, uninstall, verify, troubleshoot
- [docs/FORMAT-ZJS-M12W.md](docs/FORMAT-ZJS-M12W.md): the stream format, measured, with proof
- [docs/PPD.md](docs/PPD.md): how the PPD is derived
- [docs/PERFORMANCE.md](docs/PERFORMANCE.md): C against Rust, timings
- [docs/dev/](docs/dev): engineering notes (Rust architecture, Gatekeeper measurement, toolchain pre-flight)

Repository map: `src/` (C reference filter), `rust/` (the shipped filter), `packaging/` (installer, PPD, system test),
`tests/` (unit, e2e, golden, differential), `captures/` (HP's output, the oracle), `third_party/jbig/` (JBIG-KIT 2.1).

## Support the project

This driver is free. If it kept your printer in use, you can [make a donation](https://github.com/sponsors/atelier-sam), one-time or monthly, for any amount (a GitHub account is needed).
A donation does not buy support or extra features.

## License

GPL-2.0-or-later, see [LICENSE](LICENSE). The repository bundles JBIG-KIT by Markus Kuhn (GPL-2.0-or-later).
