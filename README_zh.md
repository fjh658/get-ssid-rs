# get-ssid-rust 📶🔓

[English](./README.md) | [中文](./README_zh.md)

> 在 **不打开定位权限（TCC）** 的前提下，通过 **SystemConfiguration** 与系统 **known‑networks** 数据库的关联，推断当前 Wi‑Fi **SSID**。  
> 这是 Swift 工具的 Rust 版本：**[fjh658/get-ssid（Swift）](https://github.com/fjh658/get-ssid)**

---

## 为什么在 macOS 26+ 上常见方法拿不到 SSID（未开定位）

关闭定位后，常见手段基本都会失效：

```bash
# 1) 私有 airport 可执行（已不存在）
/System/Library/PrivateFrameworks/Apple80211.framework/Versions/Current/Resources/airport -i
zsh: no such file or directory: /System/Library/PrivateFrameworks/Apple80211.framework/Versions/Current/Resources/airport
```

```bash
# 2) networksetup（未关联时不会返回 SSID）
/usr/sbin/networksetup -getairportnetwork en0
You are not associated with an AirPort network.
```

```text
# 3) wdutil info（在未授权时显示 “SSID: <redacted>”）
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
// 4) system_profiler（当前网络信息里的 SSID 被隐藏）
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

**结论：** 在现代 macOS（11+ 到 26），直接拿 SSID 基本都被定位权限保护。我们需要一种**不启用 CoreLocation/CoreWLAN** 的变通方法。

---

## 实现原理（无需定位）

1. **读取系统已知网络库**  
   `/Library/Preferences/com.apple.wifi.known-networks.plist`（system scope）。  
   读取一般需要 **root** 或 **setuid** 二进制。

2. **通过 SystemConfiguration 获取当前网络环境**（不涉及 CoreLocation）：
   - DHCP **ServerIdentifier**（强特征）
   - IPv4 **Router**（中等特征，来自 `PrimaryService/IPv4`）
   - （可选）IORegistry 获取 Wi‑Fi 频道（本 Rust 版本先省略）

3. **在 known‑networks 中打分选优**：
   - DHCP 精确匹配 → **0.85**
   - Router 匹配（顶层/BSS） → **0.70 / 0.72**
   - 平分用最新时间字段打破（若存在）

4. **不调用外部命令**，不依赖 CoreLocation/CoreWLAN。

> 设计细节可参考 Swift 版仓库：**[fjh658/get-ssid](https://github.com/fjh658/get-ssid)**。

---

## 构建

### 方式 A — Cargo
```bash
cargo build --release
```

### 方式 B — Makefile（编译 arm64 + x86_64 并用 `lipo` 合并通用包）
```bash
# 一步出通用二进制：
make universal

# 只编译切片：
make mac

# 清理：
make clean
```

**最低系统版本：** `MACOS_DEPLOY_TARGET=11.0`（默认）。可自行覆盖：
```bash
make universal MACOS_DEPLOY_TARGET=11.0
```

最终通用二进制位置：
```
target/universal-macos/get-ssid-rust
```

---

## 权限（读取系统 plist）

可直接 `sudo` 运行，或对**二进制文件**进行一次 **setuid**：
```bash
# 方案 A
sudo ./get-ssid-rust en0

# 方案 B（进阶，仅对二进制文件执行）
sudo chown root ./get-ssid-rust && sudo chmod +s ./get-ssid-rust
```

> 程序用 **`O_NOFOLLOW`** 打开 plist，并检查属主为 **root**；  
> 读取完成后立即 **drop privileges**。

---

## 使用方法

```bash
# 查看帮助 / 版本
./get-ssid-rust --help
./get-ssid-rust --version

# 自动选择主数据接口
./get-ssid-rust

# 严格绑定到指定接口（例如 en0）
./get-ssid-rust en0
```

- 如果传入存在的**有线**接口，会输出 `Unknown (not associated)` 并以 **0** 退出（这不是错误）。  
- 如果传入的接口名不存在，报错并以 **3** 退出。

### 退出码
- `0` — 成功（包含 `Unknown (not associated)`）
- `2` — 用法错误
- `3` — 显式指定接口但未找到

---

## 兼容性

- macOS **11+**（Big Sur → Sonoma → Sequoia/26）。  
- 若需兼容更老系统，可像 Swift 版一样加上 **IORegistry 回退**（`IO80211SSID_STR` 等）。

---

## 安全

- 使用 `O_NOFOLLOW` 打开文件，校验为普通文件且属主为 root；  
- 读取后立刻调用 `setgid/getgid` 与 `setuid/getuid` 降权；  
- 不调用外部命令。

---

## FAQ

**Q：为什么不直接用 CoreWLAN / CoreLocation？**  
A：它们需要定位权限或用户授权。本项目目标是避免 TCC 交互，适合守护进程/批处理场景。

**Q：输出 `Unknown (not associated)` 是出错吗？**  
A：不是。表示该接口当前未关联到 Wi‑Fi（或你给的是有线接口）。退出码为 0。

**Q：我想要像 Swift 一样的 IORegistry 频道/SSID 回退。**  
A：可以加，建议放到 feature flag 下。欢迎提 issue/PR。

---

## 相关

- Swift 原版：**[fjh658/get-ssid](https://github.com/fjh658/get-ssid)**

---

## 许可证

MIT
