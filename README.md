# get-ssid-rust 📶🔓

[English](./README.md) | [中文](./README_zh.md)

> Print the current Wi‑Fi **SSID** on macOS **without** Location/TCC by correlating **SystemConfiguration** with the system **known‑networks** database.  
> Rust port of the Swift tool here → **[fjh658/get-ssid (Swift)](https://github.com/fjh658/get-ssid)**

---

## Why common methods fail on macOS 26+ (without Location)

When Location (TCC) is OFF, many usual ways won’t return SSID anymore:

```bash
# 1) Private Apple80211 binary (no longer present)
/System/Library/PrivateFrameworks/Apple80211.framework/Versions/Current/Resources/airport -i
zsh: no such file or directory: /System/Library/PrivateFrameworks/Apple80211.framework/Versions/Current/Resources/airport
```

```bash
# 2) networksetup (doesn't reveal SSID when not associated)
/usr/sbin/networksetup -getairportnetwork en0
You are not associated with an AirPort network.
```

```text
# 3) wdutil info (shows “SSID: <redacted>” without permission)
————————————————————————————————————————————————————————————————————
NETWORK
————————————————————————————————————————————————————————————————————
    Primary IPv4         : en0 (Wi‑Fi / 9E1F…ED94)
                         : 192.168.1.6
    Primary IPv6         : None
    DNS Addresses        : 192.168.1.1
    Apple                : Reachable
————————————————————————————————————————————————————————————————————
WIFI
————————————————————————————————————————————————————————————————————
    MAC Address          : <redacted>
    Interface Name       : en0
    Power                : On [On]
    Op Mode              : STA
    SSID                 : <redacted>
    BSSID                : <redacted>
```

```json
// 4) system_profiler (SSID hidden under current network info)
{
  "SPAirPortDataType": [
    {
      "spairport_airport_interfaces": [
        {
          "_name": "en0",
          "spairport_current_network_information": {
            "_name": "<redacted>"
          }
        }
      ]
    }
  ]
}
```

**Conclusion:** On modern macOS (11+ through 26), direct SSID access is gated behind Location. We need a workaround that does **not** request CoreLocation or CoreWLAN.

---

## How this works (no Location needed)

1. **Read the system known‑networks DB**  
   `/Library/Preferences/com.apple.wifi.known-networks.plist` (system scope).  
   Reading typically requires **root** or a **setuid** binary.

2. **Collect the current network environment** via **SystemConfiguration** (no CoreLocation):
   - DHCP **ServerIdentifier** (strong signal)
   - IPv4 **Router** from `PrimaryService/IPv4` (medium)
   - (Optional) Wi‑Fi channel from IORegistry → omitted in this Rust cut, can be added later

3. **Score candidates** in known‑networks and pick the best:
   - DHCP exact match → **0.85**
   - Router match (top/BSS) → **0.70 / 0.72**
   - Tie‑break using the most recent timestamp if present

4. **No external commands**, no CoreLocation/CoreWLAN frameworks.

> For the original Swift design & discussion, see: **[fjh658/get-ssid](https://github.com/fjh658/get-ssid)**.

---

## Build

### Option A — Cargo
```bash
cargo build --release
```

### Option B — Makefile (macOS slices + universal via `lipo`)
```bash
# Build both slices and merge into a universal binary:
make universal

# Or just compile slices:
make mac

# Clean:
make clean
```

**Minimum macOS target:** `MACOS_DEPLOY_TARGET=11.0` (default). You can override:
```bash
make universal MACOS_DEPLOY_TARGET=11.0
```

The resulting universal binary is at:
```
target/universal-macos/get-ssid-rust
```

---

## Privileges (to read the system plist)

Run with `sudo`, **or** grant setuid once **(binary file only)**:
```bash
# Option A
sudo ./get-ssid-rust en0

# Option B (advanced)
sudo chown root ./get-ssid-rust && sudo chmod +s ./get-ssid-rust
```

> The code opens the plist with **`O_NOFOLLOW`** and verifies owner is **root**.  
> Effective privileges are dropped **immediately** after the file is read.

---

## Usage

```bash
# Show help / version
./get-ssid-rust --help
./get-ssid-rust --version

# Use primary data interface (auto)
./get-ssid-rust

# Strictly bind to a specific interface (e.g., en0)
./get-ssid-rust en0
```

- If you pass a **wired** interface that exists, the tool prints `Unknown (not associated)` and exits **0**.  
- If you pass a non‑existent interface, it prints an error and exits **3**.

### Exit codes
- `0` — success (including `Unknown (not associated)`)
- `2` — usage error
- `3` — interface not found (when iface explicitly provided)

---

## Compatibility

- macOS **11+** (Big Sur → Sonoma → Sequoia/26).  
- On older macOS you can extend this port with **IORegistry fallback** (e.g., `IO80211SSID_STR`), similar to the Swift version.

---

## Security notes

- Open plist with `O_NOFOLLOW`; verify regular file & owned by root.  
- Drop effective privileges with `setgid/getgid` and `setuid/getuid` right after file read.  
- No shelling out to external commands.

---

## FAQ

**Q: Why not use CoreWLAN or CoreLocation?**  
A: They require Location (TCC) or user consent. This project intentionally avoids both to fit headless/agent scenarios.

**Q: The tool prints `Unknown (not associated)`. Is that an error?**  
A: No. It means the chosen interface is not associated to Wi‑Fi (or you selected a wired iface). Exit code is 0.

**Q: I want channel/IORegistry fallback like the Swift one.**  
A: That can be added with IOKit bindings behind a feature flag. Open an issue/PR.

---

## Related

- Swift original: **[fjh658/get-ssid](https://github.com/fjh658/get-ssid)**

---

## License

MIT
