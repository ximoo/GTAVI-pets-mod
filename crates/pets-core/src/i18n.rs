//! Companion Pets strings (`cp_i18n.h` / `i18n.cpp`).

/// `cp::Lang`. Turkish is kept from upstream (frozen); English and Chinese are maintained in the
/// Standalone companion-pet mod port.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Language {
    Tr,
    En,
    Zh,
}

/// `cp::Lang` alias.
pub type Lang = Language;

const TABLE: &[(&str, &str, &str, &str)] = &[
    ("mod_title", "Yoldaş Hayvanlar", "Companion Pets", "伴侣宠物"),
    ("mod_ready", "Hazır", "Ready", "准备就绪"),
    ("need_invoker", "Invoker hazır değil", "Invoker not ready", "原生调用未就绪"),
    ("lang_toggle", "Dil: Türkçe", "Language: English", "语言：中文"),
    ("adopt", "Sahiplen / Çağır", "Adopt / Summon", "领养 / 召唤"),
    ("dismiss", "Gönder", "Dismiss", "解散"),
    ("release", "Serbest bırak", "Release", "放生"),
    ("species_dog", "Köpek", "Dog", "狗"),
    ("species_cat", "Kedi", "Cat", "猫"),
    ("species_alligator", "Timsah", "Alligator", "短吻鳄"),
    ("breed", "Irk", "Breed", "品种"),
    ("name", "İsim", "Name", "名字"),
    ("cmd_follow", "Takip et", "Follow", "跟随"),
    ("cmd_sit", "Otur / Bekle", "Sit / Stay", "坐下 / 等待"),
    ("cmd_come", "Gel", "Come", "过来"),
    ("cmd_attack", "Saldır", "Attack", "攻击"),
    ("cmd_feed", "Besle", "Feed", "喂食"),
    ("cmd_pet", "Sev", "Pet", "抚摸"),
    ("cmd_carry", "Kucağa al / bırak", "Pick up / put down", "抱起 / 放下"),
    ("hunger", "Açlık", "Hunger", "饥饿"),
    ("affection", "Sevgi", "Affection", "亲密度"),
    ("status_following", "Takip ediyor", "Following", "跟随中"),
    ("status_staying", "Bekliyor", "Staying", "等待中"),
    ("status_coming", "Geliyor", "Coming", "过来了"),
    ("status_roaming", "Etrafta geziniyor", "Roaming", "附近漫游"),
    ("cmd_roam", "Burada gezin", "Roam here", "在此漫游"),
    ("status_attacking", "Saldırıyor", "Attacking", "攻击中"),
    ("status_vehicle", "Araçta", "In vehicle", "在车上"),
    ("status_entering_vehicle", "Araca biniyor…", "Entering vehicle…", "正在上车…"),
    ("status_carried", "Kucakta", "Carried", "被抱着"),
    ("status_put_down", "Yere bırakıldı", "Put down", "已放下"),
    ("status_too_big", "Çok büyük — kucaklanamaz", "Too big to carry", "太大了，抱不动"),
    ("status_teleported", "Yanına ışınlandı", "Teleported nearby", "已传送到身边"),
    ("status_dismissed", "Gönderildi", "Dismissed", "已解散"),
    ("status_released", "Serbest bırakıldı", "Released", "已放生"),
    ("status_spawning", "Çağrılıyor…", "Spawning…", "召唤中…"),
    ("status_wait", "Bekle…", "Please wait", "请稍候…"),
    ("status_spawn_fail", "Çağırma başarısız", "Spawn failed", "召唤失败"),
    ("status_no_target", "Hedef yok", "No target", "没有目标"),
    ("status_fed", "Beslendi", "Fed", "已喂食"),
    ("status_petted", "Sevildi", "Petted", "已抚摸"),
    ("status_obey_slow", "İtaat yavaş", "Slow to obey", "反应迟缓"),
    ("opt_invincible", "Ölümsüzlük", "Invincibility", "无敌"),
    ("opt_sniff", "Uyuşturucu ara", "Sniff out drugs", "嗅探毒品"),
    ("opt_boot", "Oyun başlayınca çağır", "Spawn on boot", "开局自动召唤"),
    ("opt_blip", "Harita işareti", "Map blip", "地图标记"),
    ("opt_hud", "HUD göster", "Show HUD", "显示 HUD"),
    ("look", "Görünüm", "Look", "外观"),
    ("opt_hud_pos", "HUD konumu", "HUD position", "HUD 位置"),
    ("hud_pos_0", "sol üst", "top left", "左上"),
    ("hud_pos_1", "üst orta", "top centre", "顶部居中"),
    ("hud_pos_2", "sağ üst", "top right", "右上"),
    ("hud_pos_3", "sağ alt", "bottom right", "右下"),
    ("hud_pos_4", "sol alt", "bottom left", "左下"),
    ("hud_pos_5", "mini haritanın yanı", "beside the minimap", "小地图旁"),
    ("home_add", "Burası ev: burada gezsin", "Make this a home", "设为家：让它在这里自由活动"),
    ("home_remove", "Burası artık ev değil", "Remove this home", "取消这里的家"),
    (
        "home_set",
        "Ev kaydedildi",
        "Home saved - the pet roams here by itself",
        "已设为家 — 它会自己在这里活动",
    ),
    ("home_gone", "Ev silindi", "Home removed", "已移除这个家"),
    ("opt_vehicle", "Araç yolcusu", "Vehicle passenger", "乘车上车"),
    ("opt_attack", "Saldırı komutu", "Attack command", "攻击指令"),
    (
        "help_keys",
        "F6 menü | E/X etkileşim | Num0 çağır | N1-9 komutlar | dil: menü",
        "F6 menu | E/X interact | Num0 summon | N1-9 commands | language: menu",
        "F6 菜单 | E/X 互动/羁绊 | 小键盘0 召唤/解散 | 小键盘1-9 指令 | 语言：菜单",
    ),
    ("test_spawn_human", "Test: ambient insan pedi", "Test: spawn ambient human", "测试：生成路人 NPC"),
    ("untested", "UYARI: Oyunda test edilmedi", "WARNING: Untested in-game", "警告：尚未在游戏内验证"),
    ("hud_hint_f6", "F6 menü", "F6 menu", "F6 菜单"),
    ("on", "Açık", "On", "开"),
    ("off", "Kapalı", "Off", "关"),
    ("hud_following", "TAKİPTE", "FOLLOWING", "跟随"),
    ("hud_staying", "BEKLİYOR", "STAYING", "等待"),
    ("hud_coming", "GELİYOR", "COMING", "过来"),
    ("hud_roaming", "GEZİYOR", "ROAMING", "漫游"),
    ("hud_attacking", "SALDIRIYOR", "ATTACKING", "攻击"),
    ("hud_vehicle", "ARAÇTA", "IN VEHICLE", "车上"),
    ("hud_entering", "ARACA BİNİYOR", "ENTERING VEHICLE", "上车中"),
    ("hud_carried", "KUCAKTA", "CARRIED", "被抱"),
    ("hud_spawning", "ÇAĞRILIYOR…", "SPAWNING…", "召唤中"),
    ("hud_defending", "KORUYOR", "DEFENDING", "守护"),
    ("hud_passive", "PASİF", "PASSIVE", "被动"),
    ("hud_attacks_off", "SALDIRI KAPALI", "ATTACKS OFF", "不攻击"),
    ("hud_hold", "TUTUŞ", "HOLD", "擒抱"),
    ("hud_lethal", "ÖLDÜRÜCÜ", "LETHAL", "致命"),
    ("hud_hurt", "YARALI", "HURT", "受伤"),
    ("hud_searching", "ARIYOR", "SEARCHING", "搜寻"),
    ("hud_scent", "KOKU ALDI", "ON A SCENT", "嗅到气味"),
    ("hud_found", "BULDU", "FOUND IT", "找到了"),
    ("hud_menu_title", "YOLDAŞ HAYVANLAR", "COMPANION PETS", "伴侣宠物"),
    ("hud_default_name", "Yoldaş", "Companion", "伴侣"),
    (
        "menu_hint",
        "↑↓ Seç   ←→ Ayarla   F6 / Esc Kapat",
        "↑↓ Select   ←→ Adjust   F6 / Esc Close",
        "↑↓ 选择   ←→ 调整   F6 / Esc 关闭",
    ),
    ("seat_front", "Front seat", "Front seat", "副驾驶"),
    ("seat_back", "Back seat", "Back seat", "后排"),
    ("seat_bed", "Truck bed", "Truck bed", "货斗"),
    ("roam_failed", "Gezinme çalışmadı", "Roam failed - staying instead", "漫游失败 — 原地等待"),
    (
        "target_released",
        "Hedef serbest",
        "Target released - finish it",
        "目标已放开 — 补刀解决它",
    ),
    ("lethal_on", "Lethal tackles: ON", "Lethal tackles: ON", "致命擒抱：开启"),
    ("lethal_off", "Lethal tackles: off", "Lethal tackles: off", "致命擒抱：关闭"),
    ("play_on", "Oyun: diski at", "Play: throw the disc", "游戏：投掷飞盘"),
    ("play_off", "Oyun: açık, disk yok", "Play: on, but no disc", "游戏：开启，但没有飞盘"),
    ("test_spawned", "Test insan pedi spawn edildi", "Test human ped spawned", "测试：路人 NPC 已生成"),
    (
        "test_spawning",
        "Test: ambient insan pedi çağrılıyor",
        "Test: spawning ambient human ped",
        "测试：正在生成路人 NPC",
    ),
    ("summoned_fmt", "%s çağrıldı", "%s summoned", "%s 已被召唤"),
    ("engaging_fmt", "%s hedefe gidiyor", "%s engaging target", "%s 正在接近目标"),
    (
        "sniff_outside_fmt",
        "%s uyuşturucu kokusu aldı: %s",
        "%s smells drugs near: %s",
        "%s 嗅到毒品气味：%s",
    ),
    ("sniff_found_fmt", "%s uyuşturucu buldu: %s", "%s found drugs: %s", "%s 发现了毒品：%s"),
    ("bond_row", "Bağ", "Bond", "羁绊"),
    ("bond_row_fmt", "Bağ: Lv%s %s (%s/%s)", "Bond: Lv%s %s (%s/%s)", "羁绊：Lv%s %s (%s/%s)"),
    ("bond_level_0", "Bağsız", "Unbonded", "未羁绊"),
    ("bond_level_1", "Yeni Dost", "New Friend", "初识"),
    ("bond_level_2", "Yoldaş", "Companion", "伙伴"),
    ("bond_level_3", "En İyi Dost", "Best Friend", "挚友"),
    ("bond_started", "Bağ kuruluyor…", "Bonding…", "正在建立羁绊…"),
    ("bond_up_fmt", "Bağ Lv%s oldu: %s", "Bond raised to Lv%s: %s", "羁绊提升到 Lv%s：%s"),
    ("bond_max", "Bağ dolu.", "Bond maxed.", "羁绊已满。"),
    ("roster", "Yoldaşlar", "Companions", "同伴名册"),
    ("roster_row_fmt", "Yoldaşlar: %s/%s", "Companions: %s/%s", "同伴名册：%s/%s"),
    ("roster_empty", "Yok", "None", "暂无"),
    ("roster_full", "Yoldaş listesi dolu (%s/%s).", "Companion roster is full (%s/%s).", "同伴名册已满（%s/%s）。"),
    ("roster_summon_fmt", "%s artık aktif yoldaşın.", "%s is now your active companion.", "%s 已出战。"),
    ("seat", "Araç koltuğu", "Vehicle seat", "乘车位置"),
    ("seat_auto", "Otomatik", "Auto", "自动"),
    ("seat_deck", "Güverte", "Deck", "甲板"),
    ("seat_none", "Koltuk yok", "No seat", "不乘车"),
    ("seat_row_fmt", "Koltuk: %s", "Seat: %s", "乘车位置：%s"),
    ("seat_switch_one", "Bu araçta tek koltuk var.", "Only one seat on this vehicle.", "这辆车只有一个可用位置。"),
    ("prompt_bond_hold", "Bağ kurmak için %s basılı tut", "Hold %s to bond", "按住 %s 建立羁绊"),
    ("prompt_revive_hold", "%2$s canlandırmak için %1$s basılı tut", "Hold %s to revive %s", "按住 %s 复活 %s"),
    ("prompt_stay", "Bekle", "Stay", "停留"),
    ("prompt_follow", "Takip et", "Follow", "跟随"),
    ("prompt_feed", "Besle", "Feed", "喂食"),
    ("prompt_praise", "Öv", "Praise", "表扬"),
    ("prompt_rename", "Adını değiştir", "Rename", "改名"),
    ("prompt_retrieve", "Geri çağır", "Retrieve", "召回"),
    ("prompt_track", "Hedefi izle", "Track Target", "追踪目标"),
    ("adopt_ok_fmt", "%s artık yoldaşın.", "%s is now your companion.", "%s 成为了你的伙伴。"),
    ("dismissed_fmt", "%s gönderildi — başka bir köpek ya da kediyle bağ kurabilirsin.", "%s dismissed — you can bond with another dog or cat.", "%s 已解散，可与其他猫狗重新羁绊。"),
    ("died_fmt", "%s öldü. Başka köpek ve kedilerle bağ kurabilirsin.", "%s has died. You can bond with other dogs and cats.", "%s 死了。你可以与其他猫狗重新羁绊。"),
    ("bleedout_fmt", "%s kan kaybediyor — hemen canlandır.", "%s is bleeding out — revive it soon.", "%s 正在流血，快复活它。"),
    ("revive_ok_fmt", "%s ayağa kalktı.", "%s is back on its feet.", "%s 已复活。"),
    ("out_of_whistle_range_fmt", "%s ıslık menzilinin dışında. Yaklaş ve Num3 ile tekrar dene.", "%s is out of whistling range. Get closer and press Num3 to try again.", "%s 超出了口哨范围，靠近后按小键盘3 再试。"),
    ("wait_outside_fmt", "%s içeri girmez ve Num3 ıslığına cevap vermez.", "%s won't follow you inside or answer Num3 whistles.", "%s 不会跟随进入室内，也不会回应小键盘3 的口哨。"),
    ("lost_waiting_fmt", "%s kayboldu — geri çağırmak için Num3'e bas.", "%s is lost — press Num3 to whistle it back.", "%s 走散了 — 按小键盘3 吹口哨召回。"),
    ("follow_failed_fmt", "%s sana ulaşamıyor. Çağır ya da yaklaş.", "%s can't reach you. Call it or move closer.", "%s 过不来 — 叫它或靠近它。"),
    ("vehicle_wait_fmt", "%s için yer yok — dışarıda bekliyor.", "No room for %s — it waits outside.", "%s 在车外等待 — 车里没有位置。"),
    ("bed_too_narrow_fmt", "%s kasa için çok büyük — dışarıda bekliyor.", "%s is too big for the truck bed — waiting outside.", "%s 体型太大，无法进后斗 — 在车外等待。"),
    ("status_bonding", "Bağ kuruluyor", "Bonding", "建立羁绊中"),
    ("status_downed", "Kan kaybediyor", "Bleeding out", "流血濒死"),
    ("status_lost", "Kayıp", "Lost", "走散了"),
    ("status_waiting_door", "Kapıda bekliyor", "Waiting at the door", "在门口等待"),
    ("status_vehicle_wait", "Aracın yanında bekliyor", "Waiting by the vehicle", "在车旁等待"),
    ("status_reviving", "Canlandırılıyor…", "Reviving…", "正在复活…"),
    ("tutorial_bond_1", "Bağ kurmaya başlamak için bu köpeği okşa.", "Pat this dog to start bonding with it.", "抚摸这只狗，开始建立羁绊。"),
    ("tutorial_bond_2", "Etkileşim tuşunu basılı tutarak daha hızlı bağ kurabilirsin.", "You can now bond with it faster by holding the interact key.", "现在按住互动键可以更快建立羁绊。"),
    ("tutorial_bond_3", "Bir köpek yoldaşın var. Seni takip eder, avlanmana yardım eder ve korur.", "You have a dog companion. It follows, hunts and protects you.", "你有了狗伙伴，它会跟随、协助狩猎并保护你。"),
    ("tutorial_meal", "Petini avladığın hayvanlarla ya da etle besle.", "Feed your pet with hunted animals or meat.", "用猎物或肉喂食你的宠物。"),
    ("tutorial_low_health", "Petin yaralandı. İyileştirmek için besle.", "Your pet is hurt. Feed it to heal.", "宠物受伤了，喂食可以治疗。"),
    ("tutorial_predator", "Petin yakındaki tehlikeyi sezip seni uyaracak.", "Your pet senses danger nearby and will warn you.", "宠物察觉到附近有危险，会向你预警。"),
    ("tutorial_fetch", "Petin oturmadığında avladığın hayvanları senin için işaretler.", "Your pet marks hunted animals for you while not sitting.", "宠物会为你标记猎物（坐下时不标记）。"),
    ("tutorial_tracking", "Petin hayvanları senden daha hızlı izleyebilir.", "Your pet can track animals faster than you.", "宠物能比你更快追踪猎物。"),
// Standalone VISE pause-menu settings page (data-driven UI strings).
    ("settings_title", "GTA-VI-PETs · Evcil Hayvan Ayarları", "GTA-VI-PETs · Pet Settings", "GTA-VI-PETs · 宠物设置"),
    ("settings_hint", "↑↓ Seç   ←→ / A Ayarla   Esc / B Geri", "Up/Down select   Left/Right / A adjust   Esc / B back", "↑↓ 选择   ←→ / A 调整   Esc / B 返回"),
    ("settings_on", "Açık", "ON", "已启用"),
    ("settings_off", "Kapalı", "OFF", "已关闭"),
    ("settings_row_0", "Evcil hayvanı etkinleştir", "Enable pet", "启用宠物"),
    ("settings_row_1", "Saldırı ölümcül", "Attack lethal", "攻击致命"),
    ("settings_row_2", "Otomatik savunma", "Auto defend", "自动护主"),
    ("settings_row_3", "Gerçek takip (ışınlanma yok)", "Real follow (no teleport)", "真实跟随（不瞬移）"),
    ("settings_row_4", "Kamyonet kasasına izin ver", "Allow truck bed", "允许皮卡后斗"),
    ("settings_row_5", "HUD göster", "Show HUD", "显示 HUD"),
    ("settings_row_6", "Evcil hayvan yenilmez", "Invincible dog", "宠物无敌"),
    ("settings_row_7", "İçeri girmeye izin ver", "Allow entering interiors", "允许进入室内"),
    ("settings_row_8", "Düdük sesi", "Whistle volume", "口哨音量"),
    ("settings_row_9", "Arama yarıçapı", "Search radius", "搜毒半径"),
    ("settings_row_10", "Gezinme yarıçapı", "Roam radius", "游荡半径"),
    ("settings_row_11", "Işınlanma mesafesi", "Teleport distance", "瞬移距离"),
    ("settings_row_12", "Durum", "Status", "状态"),
    ("settings_row_13", "Görünüm", "Look", "外观"),
// Native GameUI 3-tab settings page (keys referenced by config/ui_layout.json).
    ("settings_gameui_title", "GTA-VI-PETs · Ayarlar", "GTA-VI-PETs · Settings", "GTA-VI-PETs · 原生设置"),
    ("settings_gameui_status", "Durum: %s · %s", "Status: %s · %s", "状态：%s · %s"),
    ("settings_gameui_enabled", "Etkin", "Enabled", "已启用"),
    ("settings_gameui_disabled", "Devre dışı", "Disabled", "已关闭"),
    ("settings_gameui_apply", "Uygula", "Apply", "应用"),
    ("settings_gameui_cancel", "İptal", "Cancel", "取消"),
    ("settings_tab_pet", "Evcil Hayvan", "Pet", "宠物"),
    ("settings_tab_roster", "Kadro", "Roster", "名册"),
    ("settings_tab_appearance", "Görünüm ve Tuşlar", "Appearance & Keys", "外观与按键"),
    ("settings_section_pet", "Davranış", "Behaviour", "行为设置"),
    ("settings_section_roster", "Yoldaşlar", "Companions", "羁绊档案"),
    ("settings_section_appearance", "Görünüm", "Appearance", "外观设置"),
    ("settings_roster_slot_0", "Yoldaş %s", "Companion %s", "档案 %s"),
    ("settings_roster_slot_1", "Yoldaş %s", "Companion %s", "档案 %s"),
    ("settings_roster_slot_2", "Yoldaş %s", "Companion %s", "档案 %s"),
    ("settings_roster_state_active", "Aktif", "Active", "随行"),
    ("settings_roster_state_stabled", "Barınakta", "Stabled", "收进窝"),
    ("settings_roster_act_active", "Aktif yap", "Set active", "设为随行"),
    ("settings_roster_act_summon", "Çağır", "Summon", "召唤"),
    ("settings_roster_act_follow", "Takip et", "Follow", "跟随"),
    ("settings_roster_act_stay", "Bekle", "Stay", "坐下等待"),
    ("settings_roster_act_bond", "Sev / bağ", "Pet / bond", "抚摸亲密"),
    ("settings_roster_act_release", "Serbest bırak", "Release", "放生"),
    ("settings_roster_rename", "Adı değiştir", "Rename", "改名"),
    ("settings_roster_history", "Geçmiş %s", "History %s", "历史 %s"),
    ("settings_appearance_preview", "3D önizleme", "3D preview", "3D 预览"),
    ("settings_outfit_harness", "Koşum", "Harness", "背带"),
    ("settings_outfit_collar", "Tasma", "Collar", "项圈"),
    ("settings_outfit_armor", "Koruma", "Armor", "护具"),
    ("settings_outfit_pattern", "Desen", "Pattern", "花色"),
    ("settings_key_capture", "Tuş ata", "Rebind key", "改键捕获"),
    ("settings_key_defaults", "Varsayılan tuşlar", "Restore defaults", "恢复默认键位"),
    ("settings_key_legacy_f6", "F6 paneli", "F6 panel", "恢复 F6 面板"),
    ("interact_title", "İkili etkileşim", "Partner interaction", "双主角互动"),
    ("interact_hint", "↑↓ Seç   Enter Onay   Esc Kapat", "↑↓ Select   Enter Confirm   Esc Close", "↑↓ 选择   Enter 确认   Esc 关闭"),
    ("interact_partner_lucia", "Lucia", "Lucia", "露西娅"),
    ("interact_partner_jason", "Jason", "Jason", "杰森"),
    ("interact_pet_status_fmt", "Bağ seviyesi %s", "Bond level %s", "羁绊等级 %s"),
    ("interact_row_summon", "Çağır / bırak", "Summon / dismiss", "召唤 / 解散"),
    ("interact_row_follow", "Takip et", "Follow", "跟随"),
    ("interact_row_stable", "Barınağa al", "Send to kennel", "收进窝"),
    ("interact_row_play", "Sev / oyna", "Pet / play", "抚摸 · 玩乐"),
    ("interact_row_handover_weapon", "Silahı uzat", "Hand over weapon", "递枪"),
    ("interact_row_carry_bag", "Çanta taşı", "Carry bag", "拿包"),
    ("interact_row_contraband_bring", "Eşyayı getir", "Bring contraband", "带回可销赃物"),
    ("interact_row_rename", "Adı değiştir", "Rename", "改名"),
    ("interact_row_outfit", "Görünüm", "Outfit preview", "外观与换装"),
    ("interact_row_release", "Serbest bırak", "Release", "放生（解散）"),
];

/// `cp::tr`: returns the translated string for `key`, or `key` itself when it is unknown.
pub fn tr<'a>(lang: Language, key: &'a str) -> &'a str {
    for &(k, tr, en, zh) in TABLE {
        if k == key {
            return match lang {
                Language::Tr => tr,
                Language::En => en,
                Language::Zh => zh,
            };
        }
    }
    key
}

/// `cp::lang_toggle`: cycles En and Zh; Turkish toggles to Chinese.
pub fn lang_toggle(lang: Language) -> Language {
    match lang {
        Language::Zh => Language::En,
        _ => Language::Zh,
    }
}

/// `cp::lang_str`: "tr", "zh" or "en".
pub fn lang_str(lang: Language) -> &'static str {
    match lang {
        Language::Tr => "tr",
        Language::Zh => "zh",
        Language::En => "en",
    }
}

/// `cp::lang_from`: only exact "zh" and "tr" select Chinese and Turkish; anything else is English.
pub fn lang_from(s: &str) -> Language {
    match s {
        "zh" => Language::Zh,
        "tr" => Language::Tr,
        _ => Language::En,
    }
}

const NAMES_TR: &[&str] = &[
    "Chop", "Max", "Pamuk", "Boncuk", "Kara", "Lokum", "Tekir", "Zeytin", "Mırmır", "Karamel", "Duman",
    "Fındık", "Pasha", "Luna", "Rex", "Mia",
];
const NAMES_EN: &[&str] = &[
    "Chop", "Max", "Buddy", "Luna", "Shadow", "Daisy", "Rex", "Milo", "Coco", "Pepper", "Scout", "Nala",
    "Ace", "Bella", "Rocky", "Willow",
];
const NAMES_ZH: &[&str] = &[
    "阿柴", "小黑", "旺财", "来福", "豆豆", "小白", "球球", "大黄", "旺仔", "阿福", "雪球", "可乐", "馒头",
    "包子", "糯米", "闪电",
];

/// `cp::name_presets`: the preset pet names for a language (16 entries each).
pub fn name_presets(lang: Language) -> &'static [&'static str] {
    match lang {
        Language::Tr => NAMES_TR,
        Language::Zh => NAMES_ZH,
        Language::En => NAMES_EN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translations_cover_all_languages() {
        assert_eq!(tr(Language::Tr, "mod_title"), "Yoldaş Hayvanlar");
        assert_eq!(tr(Language::En, "mod_title"), "Companion Pets");
        assert_eq!(tr(Language::Zh, "mod_title"), "伴侣宠物");

        assert_eq!(tr(Language::Tr, "status_too_big"), "Çok büyük — kucaklanamaz");
        assert_eq!(tr(Language::En, "status_entering_vehicle"), "Entering vehicle…");
        assert_eq!(tr(Language::Zh, "status_entering_vehicle"), "正在上车…");

        assert_eq!(tr(Language::Zh, "menu_hint"), "↑↓ 选择   ←→ 调整   F6 / Esc 关闭");
        assert_eq!(tr(Language::Tr, "help_keys"), "F6 menü | E/X etkileşim | Num0 çağır | N1-9 komutlar | dil: menü");
        assert_eq!(tr(Language::En, "sniff_found_fmt"), "%s found drugs: %s");
        assert_eq!(tr(Language::Zh, "sniff_outside_fmt"), "%s 嗅到毒品气味：%s");
        assert_eq!(tr(Language::Tr, "hud_attacks_off"), "SALDIRI KAPALI");
        assert_eq!(tr(Language::Zh, "home_set"), "已设为家 — 它会自己在这里活动");
    }

    #[test]
    fn recall_hints_name_the_whistle_key() {
        // Num3 (numpad 3) is the key that runs pet_cmd_come: input.rs VK_NUMPAD3 -> cmd_come.
        for lang in [Language::En, Language::Zh] {
            let lost = tr(lang, "lost_waiting_fmt");
            let range = tr(lang, "out_of_whistle_range_fmt");
            let inside = tr(lang, "wait_outside_fmt");
            let key = if lang == Language::Zh { "小键盘3" } else { "Num3" };
            assert!(lost.contains(key), "{lang:?} lost_waiting_fmt: {lost}");
            assert!(range.contains(key), "{lang:?} out_of_whistle_range_fmt: {range}");
            assert!(inside.contains(key), "{lang:?} wait_outside_fmt: {inside}");
        }
        assert!(tr(Language::Tr, "lost_waiting_fmt").contains("Num3"));
    }

    #[test]
    fn unknown_key_returns_key() {
        assert_eq!(tr(Language::Zh, "no_such_key"), "no_such_key");
        assert_eq!(tr(Language::En, ""), "");
    }

    #[test]
    fn table_keys_unique_and_all_texts_non_empty() {
        let mut keys: Vec<&str> = TABLE.iter().map(|r| r.0).collect();
        let n = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), n);
        for &(k, tr, en, zh) in TABLE {
            assert!(!k.is_empty() && !tr.is_empty() && !en.is_empty() && !zh.is_empty(), "{k}");
        }
        assert_eq!(n, 223);
    }

    #[test]
    fn zh_column_is_chinese_and_en_has_no_chinese() {
        fn has_cjk(s: &str) -> bool {
            s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
        }
        for &(k, _tr, en, zh) in TABLE {
            assert!(has_cjk(zh), "{k}: zh has no Chinese: {zh:?}");
            assert!(!has_cjk(en), "{k}: en has Chinese: {en:?}");
            assert_eq!(
                zh.matches("%s").count(),
                en.matches("%s").count(),
                "{k}: %s placeholder count differs"
            );
        }
    }

    #[test]
    fn gameui_status_and_roster_slot_placeholders_match_their_rendering() {
        for lang in [Language::Tr, Language::En, Language::Zh] {
            assert_eq!(tr(lang, "settings_gameui_status").matches("%s").count(), 2);
            for key in ["settings_roster_slot_0", "settings_roster_slot_1", "settings_roster_slot_2"] {
                assert_eq!(tr(lang, key).matches("%s").count(), 1, "{key}");
            }
        }
    }

    #[test]
    fn language_helpers_match_cpp() {
        assert_eq!(lang_str(Language::Tr), "tr");
        assert_eq!(lang_str(Language::En), "en");
        assert_eq!(lang_str(Language::Zh), "zh");

        assert_eq!(lang_from("zh"), Language::Zh);
        assert_eq!(lang_from("tr"), Language::Tr);
        assert_eq!(lang_from("en"), Language::En);
        assert_eq!(lang_from("ZH"), Language::En);
        assert_eq!(lang_from(""), Language::En);
        assert_eq!(lang_from("klingon"), Language::En);

        assert_eq!(lang_toggle(Language::Zh), Language::En);
        assert_eq!(lang_toggle(Language::En), Language::Zh);
        assert_eq!(lang_toggle(Language::Tr), Language::Zh);
    }

    #[test]
    fn name_presets_have_sixteen_names() {
        assert_eq!(name_presets(Language::Tr).len(), 16);
        assert_eq!(name_presets(Language::En).len(), 16);
        assert_eq!(name_presets(Language::Zh).len(), 16);
        assert_eq!(name_presets(Language::Tr)[0], "Chop");
        assert_eq!(name_presets(Language::Tr)[15], "Mia");
        assert_eq!(name_presets(Language::En)[2], "Buddy");
        assert_eq!(name_presets(Language::En)[15], "Willow");
        assert_eq!(name_presets(Language::Zh)[0], "阿柴");
        assert_eq!(name_presets(Language::Zh)[15], "闪电");
    }
}
