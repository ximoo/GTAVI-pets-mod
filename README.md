# GTA-VI-PETs 0.1.0

独立的 GTA VI 伴侣宠物 MOD，单个 VISE 插件 `GTA-VI-PETs.asi`，Rust 实现，兼容 VISE 1.2.5（C ABI 1.10）。

## 功能

- 可收养与携带狗、猫、短吻鳄；支持名册（最多 3 只）、切换当前随行宠物与羁绊属性。
- 世界指令：召唤 / 收起、跟随、坐下、过来、漫游、攻击（含仅瞄准目标）、喂食、抚摸、抱起 / 放下、搜毒、致命模式切换、看守切换、吹口哨。
- 交互菜单（游戏原生垂直列表菜单）：召唤 / 解散、跟随、收进窝、抚摸 · 玩乐、递枪、拿包、带回可销赃物、改名、外观与换装、放生。
- 额外能力交互：递枪、拿包、带回可销赃物、飞鸟视野、标记目标、骑乘、马鞍包（按物种能力与当前场景生效）。
- 动物可随行进入载具，含皮卡后斗落点；支持喂食、抚摸与亲密互动（键盘 `E` / 手柄 `X` 长按）。
- 原生设置页（暂停菜单 → `GTA-VI-PETs · 宠物设置`）：`宠物` / `名册` / `外观与按键` 三个标签页，含改键捕获、恢复默认键位与恢复 `F6` 面板。
- HUD 状态显示、角落提示与多语言界面（简体中文 / English / Türkçe）；配置与存档持久化，支持从旧 `companion-pets.ini` / `companion-pets\` 首次迁移。

## 环境要求

- GTA VI Xbox Series 1.0.2.1（离线故事模式）。
- VODKA 运行层 + VISE 1.2.5（`vise_core.dll`、`vise-menu.asi`、`ViceHook.dll`、`profiles\natives.1.0.2.1.json`）。`vise-menu.asi` 为 HUD 绘制后端，必须安装，否则 HUD 不可见；交互菜单与设置页使用游戏原生 UI，不依赖自绘面板。

## 安装与卸载

1. 将 `GTA-VI-PETs.asi` 放入 VISE 插件目录（与 `vodka.exe` 对应的 `plugins\`），与 VISE 官方 bundle 共存。
2. 首次启动自动生成 `GTA-VI-PETs.ini`、`GTA-VI-PETs.log` 和 `GTA-VI-PETs\` 数据目录。
3. 卸载：删除 `GTA-VI-PETs.asi`；如需清档，再删除 `GTA-VI-PETs.ini` 与 `GTA-VI-PETs\`（建议先备份 `bonding.dat`）。

## 交互菜单（原生）

- 按 `M`（可改键）或手柄 `LB` 呼出交互菜单，以**游戏原生垂直列表菜单**呈现，单次只出现一个菜单；`↑` / `↓` 或十字键选择，`Enter` / `A` 确认，`Esc` / `B` 或再次按菜单键关闭。
- 菜单条目：召唤 / 解散、跟随、收进窝、抚摸 · 玩乐、递枪、拿包、带回可销赃物、改名、外观与换装、放生（解散）。
- 该菜单与游戏原生双主角互动并存，不替换、不遮挡游戏自身的悬浮互动与轮盘动作。

## 设置（原生设置页）

暂停菜单 → `GTA-VI-PETs · 宠物设置` 打开游戏原生设置页：

- **宠物**：启用 MOD、致命攻击、自动防御、真实跟随（不瞬移）、允许皮卡后斗、显示 HUD、无敌狗、允许进入室内、口哨音量、搜索半径、漫游半径、传送距离。
- **名册**：3 个羁绊档案槽位（设为随行 / 召唤 / 跟随 / 坐下等待 / 抚摸亲密 / 放生）、改名、历史记录。
- **外观与按键**：3D 外观预览、背带 / 项圈 / 护具 / 花色分类、改键捕获、恢复默认键位、恢复 `F6` 面板。

页内底部为 `应用` / `取消`；`Esc` / `B` 返回并回滚未应用的改动。

## 默认键位

键盘 / 鼠标：

| 按键 | 动作 | 说明 |
|---|---|---|
| `M` | `menu_toggle` | 打开 / 关闭交互菜单（旧 `F6` 可在设置页重新启用） |
| `Num0` | `summon_or_dismiss` | 召唤 / 收起宠物 |
| `Num1` | `follow` | 跟随 |
| `Num2` | `sit` | 坐下 |
| `Num3` | `come` | 过来（口哨召回） |
| `Num4` | `attack` | 攻击 |
| `Mouse5` | `attack_aimed` | 仅攻击瞄准或锁定目标 |
| `Mouse4` | `follow_release` | 跟随（次级绑定） |
| `Num5` | `play` | 抚摸 · 玩乐 |
| `Num6` | `feed` | 喂食 |
| `Num7` | `pet` | 抚摸 |
| `Num8` | `carry` | 抱起 / 放下 |
| `Num+` | `search` | 搜毒 |
| `Num-` | `toggle_lethal` | 切换致命模式 |
| `Num.` | `watch_toggle` | 看守切换 |
| `Num9` | `roam` | 漫游 |
| `E` 长按 | `bond_revive` / `wild_calm` | 亲密 / 复活；长按安抚野生动物 |
| `V` | `hud_toggle` | HUD 显示开关 |
| `B` | `bird_view_toggle` | 飞鸟视野 |
| `O` | `mark_enemy` | 标记目标 |
| `P` | `mount_ride` | 骑乘 |
| `U` | `saddle_bag` | 马鞍包 |
| `T` | `handover_weapon` | 递枪 |
| `Y` | `carry_bag` | 拿包 |
| `Z` | `contraband_bring` | 带回可销赃物 |

手柄默认绑定：

| 手柄键 | 动作 |
|---|---|
| `LB` | 打开 / 关闭交互菜单（`menu_toggle`） |
| `Y` | 召唤 / 收起 |
| `RB` | 跟随 |
| `X` 长按 | 亲密 / 安抚（`bond_revive` / `wild_calm`） |
| `A` / `B` / 十字键 | 菜单与设置页确认 / 返回 / 选择 |

其余动作可在设置页 `外观与按键` → `改键捕获` 中绑定键盘或手柄按键。`F1`–`F12`、`~`、`Q`/`W`/`A`/`S`/`D`、`Tab`、`Space`、`Enter`、`Esc`、方向键、`Insert`、`Delete` 等保留与导航键不可绑定；`E` / 手柄 `X` 仅作长按共存键。

## 配置与数据

| 文件 | 说明 |
|---|---|
| `GTA-VI-PETs.ini` | `[pets]`：`enabled`、`language`、行为开关与数值、`Disable=1` kill switch 与 K9 兼容键；`[keys]`：各动作键位、`reserved`、`legacy_f6` |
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

`GTA-VI-PETs` 0.1.0 is a standalone companion-pet mod for GTA VI (build 1.0.2.1) shipped as a single VISE 1.2.5 (C ABI 1.10) `.asi` plugin, built with Rust. It supports adopting dogs, cats and alligators, a three-slot bonding roster, world commands (summon/dismiss, follow, sit, come, roam, attack, feed, pet, carry, search, lethal toggle, watch toggle, whistle) and extra capability interactions (hand over weapon, carry bag, bring contraband, bird view, mark target, mount ride, saddle bag).

The interaction menu is opened with `M` (rebindable) or gamepad `LB` and is rendered by the game's **native vertical list menu**; settings open from the pause menu entry `GTA-VI-PETs · Pet Settings` as the game's native **Settings Page** with three tabs (Pet / Roster / Appearance & Keys), including key-capture rebinding, restore-defaults and the optional legacy `F6` panel. All 27 key actions are rebindable in `GTA-VI-PETs.ini [keys]`; default keyboard/mouse and gamepad bindings are listed above.

HUD uses `vise-menu.asi` as its draw backend. Upstream K9 core: `alborlin/gta6-companion-pets` 1.3.0 (`73a0749f`, MIT). No game assets or third-party binaries are bundled. Released under the MIT license.
