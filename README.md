# GTA-VI-PETs 0.1.0

独立的 GTA VI 伴侣宠物 MOD，单个 VISE 插件 `GTA-VI-PETs.asi`，Rust 实现，兼容 VISE C ABI 1.10。

## 功能

- 可收养与携带狗、猫、短吻鳄；支持名册（最多 3 只）、切换当前随行宠物与羁绊属性。
- 世界指令：召唤、跟随、坐下、过来、漫游、攻击、喂食、抚摸、抱起/放下、搜毒、致命模式切换、看守切换、口哨。
- 动物可随行进入载具，含皮卡后斗落点；支持喂食、抚摸与亲密互动（键盘 `E` / 手柄 `X` 长按）。
- HUD 状态显示、角落提示与多语言界面；配置与存档持久化，支持从旧 `companion-pets.ini` / `companion-pets\` 首次迁移。

## 环境要求

- GTA VI Xbox Series 1.0.2.1（离线故事模式）。
- VODKA 运行层 + VISE 1.2.5（`vise_core.dll`、`vise-menu.asi`、`ViceHook.dll`、`profiles\natives.1.0.2.1.json`）。`vise-menu.asi` 为菜单绘制后端，必须安装，否则 HUD 与菜单不可见。

## 安装与卸载

1. 将 `GTA-VI-PETs.asi` 放入 VISE 插件目录（与 `vodka.exe` 对应的 `plugins\`），与 VISE 官方 bundle 共存。
2. 首次启动自动生成 `GTA-VI-PETs.ini`、`GTA-VI-PETs.log` 和 `GTA-VI-PETs\` 数据目录。
3. 卸载：删除 `GTA-VI-PETs.asi`；如需清档，再删除 `GTA-VI-PETs.ini` 与 `GTA-VI-PETs\`（建议先备份 `bonding.dat`）。

## 默认键位

| 按键 | 功能 |
|---|---|
| `F6` | 打开/关闭宠物菜单（`Esc` 关闭） |
| `Num0` | 召唤 / 收起宠物 |
| `Num1` / `Num2` / `Num3` | Follow / Sit / Come |
| `Num4` / `Mouse5` | 攻击（Mouse5 仅攻击瞄准或锁定目标） |
| `Num5` / `Num6` / `Num7` / `Num8` | Play / Feed / Pet / Carry |
| `Num9` | Roam |
| `Num+` / `Num-` / `Num.` | Search / 切换致命 / 看守切换 |
| `Mouse4` | Follow |
| `E`（键盘）/ `X`（手柄） | 按住亲密 / 复活 |

暂停菜单 → `GTA-VI-PETs · 宠物设置` 提供 14 项配置与语言切换。

## 配置与数据

| 文件 | 说明 |
|---|---|
| `GTA-VI-PETs.ini` | `[pets] enabled`、`language`、`Disable=1` kill switch 与 K9 配置键 |
| `GTA-VI-PETs\bonding.dat` | 名册与羁绊存档 |
| `GTA-VI-PETs\pets.json` | 当前活动宠物视图与设置 |
| `GTA-VI-PETs.log` | 运行日志 |

## 构建

```bash
cargo build --offline --release -p gta-vi-pets
# 产物：target/release/gta_vi_pets.dll -> 重命名为 GTA-VI-PETs.asi
```

## 来源与许可

K9 领域核心源自公开上游 **`alborlin/gta6-companion-pets`（Companion Pets: K9 1.3.0，commit `73a0749f`，MIT）**；`looks.rs` 的 49 品种 / 162 个 look hash 源自 `companion-pets-k9/dll/src/looks.cpp:5`。ABI 与原生哈希基线为 VISE 1.2.5 SDK 与 ViceHook。详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

本项目源码以 [MIT](LICENSE) 发布，不含任何游戏原始资源或第三方二进制；与 Rockstar Games / Take-Two Interactive 无隶属关系，仅供合法拥有的游戏离线故事模式使用。

---

## English

`GTA-VI-PETs` 0.1.0 is a standalone companion-pet mod for GTA VI (build 1.0.2.1) shipped as a single VISE C ABI 1.10 `.asi` plugin. It supports adopting dogs, cats and alligators, a three-slot roster, follow/attack/search/vehicle commands, feeding, petting, bonding, HUD and configurable settings. Built with Rust; released under the MIT license. Upstream K9 core: `alborlin/gta6-companion-pets` 1.3.0 (`73a0749f`, MIT). No game assets or third-party binaries are bundled.
