//! Native hash table (deduplicated, 64-bit).
//!
//! Every hash in the C++ sources is a **64-bit** value (`constexpr uint64_t N_... = 0x...ULL`,
//! `inline constexpr uint64_t NAME = ...` in `companion/cp_natives.h`, `constexpr uint64_t ID_...`
//! in `leonida/vicehook_dyn.h` and the inline `native_init(0x...ull)` calls in
//! `companion/natives.cpp`), passed unchanged to `invoke_native(ctx, hash, &ctx)`; none of them
//! fits in 32 bits.
//!
//! `hashes::N_XXX` holds the real 64-bit value for `vise_host_api_v1::invoke_native`;
//! `hashes::full64` (re-exported as `pets_native::hashes64`) is a
//! compatibility alias with the same constants. Each item documents its C++ source `file:line`
//! list and the full 64-bit value.

macro_rules! native_hash_table {
    ($( $(#[$meta:meta])* $name:ident = $value:literal; )*) => {
        $(
            $(#[$meta])*
            pub const $name: u64 = $value;
        )*

        /// Compatibility alias for the full 64-bit hash table (`pets_native::hashes64`).
        pub mod full64 {
            $(
                $(#[$meta])*
                pub use super::$name;
            )*
        }
    };
}

native_hash_table! {
    /// `blip.hpp:10` — full hash `0x09692FFDAAB262AC`
    N_ADD_FOR_COORDS = 0x09692FFDAAB262ACu64;
    /// `attrs.cpp:55` — full hash `0x4049F64BD9922282`
    N_ADD_STORY_CHAR_TEMPERAMENT_DELTA = 0x4049F64BD9922282u64;
    /// `home_world.cpp:105` — full hash `0x88FE2CC95483DAE3`
    N_ADD_TO_CLOCK_TIME = 0x88FE2CC95483DAE3u64;
    /// `plugin.cpp:1051` — full hash `0x1C97BB4B57671734`
    N_ALLOCATE_RENDER_TARGET = 0x1C97BB4B57671734u64;
    /// `companion/cp_natives.h:82` — full hash `0x29C0E72B968EA831`
    N_APPLY_DAMAGE_TO_PED = 0x29C0E72B968EA831u64;
    /// `companion/cp_natives.h:261` — full hash `0x33E80177B03DA5B6` — (ped, outfit handle, flags)
    N_APPLY_INVENTORY_ITEM_TO_PED = 0x33E80177B03DA5B6u64;
    /// `companion/cp_natives.h:63` — full hash `0x54F86920946442C7`
    N_ATTACH_ENTITY_TO_ENTITY = 0x54F86920946442C7u64;
    /// `leonida/vicehook_dyn.h:188` — full hash `0x09692FFDAAB262AC`
    N_BLIP_ADD_FOR_COORDS = 0x09692FFDAAB262ACu64;
    /// `companion/cp_natives.h:88` — full hash `0x2591839EDC08B3D0`
    N_BLIP_ADD_FOR_ENTITY = 0x2591839EDC08B3D0u64;
    /// `leonida/vicehook_dyn.h:193` — full hash `0x15C345EFBC2ED6F4`
    N_BLIP_ADD_FOR_RADIUS = 0x15C345EFBC2ED6F4u64;
    /// `leonida/gps_route.h:18` — full hash `0x40E921D099D2C9B5`
    N_BLIP_ADD_MODIFIER = 0x40E921D099D2C9B5u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0xB8122E322D15FD34`
    N_BLIP_OVERRIDE_COLOUR = 0xB8122E322D15FD34u64;
    /// `leonida/blip_text.h:14` — full hash `0x6D506409F43F5177`
    N_BLIP_SET_TEXT = 0x6D506409F43F5177u64;
    /// `home_world.cpp:108` — full hash `0x13D4BE90ACAD1FDA`
    N_CAM_COORD = 0x13D4BE90ACAD1FDAu64;
    /// `home_world.cpp:109` — full hash `0x7A22D9359FD97A42`
    N_CAM_ROT = 0x7A22D9359FD97A42u64;
    /// `open_access.cpp:85` — full hash `0xF6411EB9DF5B40F1`
    N_CLEAR_ITEMSET = 0xF6411EB9DF5B40F1u64;
    /// `companion/cp_natives.h:45` — full hash `0xE9500D321E10C3ED`
    N_CLEAR_PED_TASKS = 0xE9500D321E10C3EDu64;
    /// `garage.cpp:86`, `home_ui.cpp:31`, `home_world.cpp:102`, `companion/cp_natives.h:46` — full hash `0x834CDF67555CB075`
    N_CLEAR_PED_TASKS_IMMEDIATELY = 0x834CDF67555CB075u64;
    /// `attrs.cpp:61` — full hash `0x415CCE4D7FD22084`
    N_CLEAR_RELATIONSHIP_VALUE_LOWER_BOUND = 0x415CCE4D7FD22084u64;
    /// `attrs.cpp:62` — full hash `0x1801667A89FC9FD1`
    N_CLEAR_RELATIONSHIP_VALUE_UPPER_BOUND = 0x1801667A89FC9FD1u64;
    /// `vicehook-0.27.0/inc/natives.h:4804` — full hash `0x9A7C26AEB0891C98` —
    /// `_CREATE_PERSISTENT_CHARACTER(Hash) -> Entity` (Heavy Weight `whoOf`, `heavy_weight.cpp:771-784`)
    N_CREATE_PERSISTENT_CHARACTER = 0x9A7C26AEB0891C98u64;
    /// `leonida/vicehook_dyn.h:175` — full hash `0x9D152BCB9D354824`
    N_COLLECTABLE_CATEGORY_GET_NUM_COLLECTABLES = 0x9D152BCB9D354824u64;
    /// `leonida/vicehook_dyn.h:174` — full hash `0x2FF01EA5AB9E37DE`
    N_COLLECTABLE_CATEGORY_GET_NUM_FOUND = 0x2FF01EA5AB9E37DEu64;
    /// `leonida/vicehook_dyn.h:172` — full hash `0xE5A161098DA2AD0D`
    N_COLLECTABLE_GET_CATEGORY = 0xE5A161098DA2AD0Du64;
    /// `leonida/vicehook_dyn.h:169` — full hash `0xB2C37E9607C2C225`
    N_COLLECTABLE_GET_NUM_FOUND = 0xB2C37E9607C2C225u64;
    /// `leonida/vicehook_dyn.h:171` — full hash `0x2BB9115365FC0DD5`
    N_COLLECTABLE_GET_NUM_TURNED_IN = 0x2BB9115365FC0DD5u64;
    /// `leonida/vicehook_dyn.h:173` — full hash `0x99A897B09FAD4B21`
    N_COLLECTABLE_GET_SUBCATEGORY = 0x99A897B09FAD4B21u64;
    /// `open_access.cpp:84`, `companion/natives.cpp:56` — full hash `0xCCDFF9A55E50E9F7`
    N_CREATE_ITEMSET = 0xCCDFF9A55E50E9F7u64;
    /// `companion/cp_natives.h:279` — full hash `0x658BF9B286B54EC8`
    N_CREATE_SCENARIO_POINT_HASH_ATTACHED_TO_ENTITY = 0x658BF9B286B54EC8u64;
    /// `companion/natives.cpp:52` — full hash `0xE5062379AFDFDD05`
    N_CREATE_VOLUME_BY_HASH = 0xE5062379AFDFDD05u64;
    /// `sprint.cpp:817` — full hash `0x19A22EB794602C16`
    N_CUT_GAMEPLAY_CAM_TO_RELATIVE_HEADING_AND_PITCH = 0x19A22EB794602C16u64;
    /// `plugin.cpp:1052` — full hash `0xB349B42239365CDF`
    N_DEALLOCATE_RENDER_TARGET = 0xB349B42239365CDFu64;
    /// `companion/cp_natives.h:22` — full hash `0x42E65B68B32C7387`
    N_DELETE_ENTITY = 0x42E65B68B32C7387u64;
    /// `companion/cp_natives.h:282` — full hash `0xB0A5FD7C7E6B7201` — takes a pointer to the handle
    N_DELETE_SCENARIO_POINT = 0xB0A5FD7C7E6B7201u64;
    /// `companion/natives.cpp:78` — full hash `0xA3B9C5ACBC079810`
    N_DELETE_VOLUME = 0xA3B9C5ACBC079810u64;
    /// `companion/natives.cpp:74` — full hash `0xEFAB646D8ED43960`
    N_DESTROY_ITEMSET = 0xEFAB646D8ED43960u64;
    /// `companion/cp_natives.h:64` — full hash `0x4071352C9B321629`
    N_DETACH_ENTITY = 0x4071352C9B321629u64;
    /// `plugin.cpp:1060`, `leonida/vicehook_dyn.h:165` — full hash `0xF863094301664992`
    N_DISABLE_CONTROL_ACTION = 0xF863094301664992u64;
    /// `leonida/vicehook_dyn.h:167` — full hash `0x2A060376D68F6D60`
    N_DISABLE_PLAYER_FIRING = 0x2A060376D68F6D60u64;
    /// `leonida/vicehook_dyn.h:189` — full hash `0xBF7F4C4E327D05E8`
    N_DOES_BLIP_EXIST = 0xBF7F4C4E327D05E8u64;
    /// `attrs.cpp:27`, `garage.cpp:79`, `home_ui.cpp:30`, `home_world.cpp:86`, `open_access.cpp:77`, `plugin.cpp:1046`, `sprint.cpp:73`, `companion/cp_natives.h:17`, `leonida/vicehook_dyn.h:134` — full hash `0xD1F0E9882BD42914`
    N_DOES_ENTITY_EXIST = 0xD1F0E9882BD42914u64;
    /// `blip.hpp:13` — full hash `0xBF7F4C4E327D05E8`
    N_DOES_EXIST = 0xBF7F4C4E327D05E8u64;
    /// `companion/cp_natives.h:280` — full hash `0x69186B2E7BEB8A53`
    N_DOES_SCENARIO_POINT_EXIST = 0x69186B2E7BEB8A53u64;
    /// `plugin.cpp:1057` — full hash `0x9F47B86CD5A28148`
    N_DRAW_SCRIPT_SPRITE_WITH_UV = 0x9F47B86CD5A28148u64;
    /// `open_access.cpp:82` — full hash `0xF3EC1BE581569450`
    N_ENABLE_WEAPON_SELECTION = 0xF3EC1BE581569450u64;
    /// `attrs.cpp:37` — full hash `0xD4074D363491668F`
    N_FORCE_SET_PED_ARMOUR_ON_BODY_PART = 0xD4074D363491668Fu64;
    /// `garage.cpp:84`, `home_world.cpp:98`, `sprint.cpp:818`, `companion/cp_natives.h:66`, `leonida/vicehook_dyn.h:142` — full hash `0x294E68AB82610485`
    N_FREEZE_ENTITY_POSITION = 0x294E68AB82610485u64;
    /// `attrs.cpp:48` — full hash `0xD6FBF21F5B371DC1`
    N_GET_ATTRIBUTE_RANK = 0xD6FBF21F5B371DC1u64;
    /// `leonida/vicehook_dyn.h:190` — full hash `0x684259FCDFE3CE68`
    N_GET_BLIP_COORDS = 0x684259FCDFE3CE68u64;
    /// `home_world.cpp:104` — full hash `0x3D4E6E6637D30DF7`
    N_GET_CLOCK_HOURS = 0x3D4E6E6637D30DF7u64;
    /// `companion/cp_natives.h:310` — full hash `0xB6C9BC961EBC05DD`
    N_GET_CLOSEST_OBJECT_OF_TYPE = 0xB6C9BC961EBC05DDu64;
    /// `companion/cp_natives.h:60` — full hash `0x58807E9B3CC54789`
    N_GET_CLOSEST_PED = 0x58807E9B3CC54789u64;
    /// `vise/sdk/include/vise_natives.hpp` / `natives.txt` — full hash `0xC9BAE7E4AD0BA2FC`
    N_GET_CLOSEST_VEHICLE = 0xC9BAE7E4AD0BA2FCu64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x34DBCCABDC3002B3`
    N_GET_CLOSEST_VEHICLE_NODE_WITH_HEADING = 0x34DBCCABDC3002B3u64;
    /// `leonida/vicehook_dyn.h:158` — full hash `0xACD84A9C13C36472`
    N_GET_CONTROL_NORMAL = 0xACD84A9C13C36472u64;
    /// `leonida/vicehook_dyn.h:164` — full hash `0x13ADF63AA47B2F63`
    N_GET_CONTROL_UNBOUND_NORMAL = 0x13ADF63AA47B2F63u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x397CA033246E825A`
    N_GET_CURRENT_LANGUAGE = 0x397CA033246E825Au64;
    /// `companion/cp_natives.h:308` — full hash `0x650F4A03C4C6F56C`
    N_GET_CURRENT_PED_WEAPON_ENTITY_INDEX = 0x650F4A03C4C6F56Cu64;
    /// `companion/cp_natives.h:39` — full hash `0x6BFF5F4A3299015D`
    N_GET_CURRENT_TARGET_FOR_PED = 0x6BFF5F4A3299015Du64;
    /// `plugin.cpp:1056` — full hash `0x92C93F43E72CA7D7`
    N_GET_DEFAULT_SCRIPT_RENDERTARGET = 0x92C93F43E72CA7D7u64;
    /// `open_access.cpp:91` — full hash `0x00D31BCE46639701`
    N_GET_DOOR_FROM_ENTITY = 0x00D31BCE46639701u64;
    /// `companion/natives.cpp:60` — full hash `0xD0BFF476779E8E5E` — _GET_ENTITIES_IN_VOLUME(volume, itemset, 3 = objects)
    N_GET_ENTITIES_IN_VOLUME = 0xD0BFF476779E8E5Eu64;
    /// `open_access.cpp:80` — full hash `0xF9ACE1E1A64A83B4`
    N_GET_ENTITIES_NEAR_POINT = 0xF9ACE1E1A64A83B4u64;
    /// `companion/cp_natives.h:104` — full hash `0xB050D415E44AFE9D`
    N_GET_ENTITY_ALPHA = 0xB050D415E44AFE9Du64;
    /// `companion/pet.cpp:2345` — full hash `0x75A99B7EA928EC77`
    N_GET_ENTITY_ATTACHED_TO = 0x75A99B7EA928EC77u64;
    /// `plugin.cpp:1049` — full hash `0xECDA45FE2912BC38`
    N_GET_ENTITY_ATTACHED_TO_PED_LEFT_HAND = 0xECDA45FE2912BC38u64;
    /// `plugin.cpp:1048` — full hash `0x562E4C2A72A20A2F`
    N_GET_ENTITY_ATTACHED_TO_PED_RIGHT_HAND = 0x562E4C2A72A20A2Fu64;
    /// `companion/cp_natives.h:62` — full hash `0x3893EDB145357016`
    N_GET_ENTITY_BONE_INDEX_BY_NAME = 0x3893EDB145357016u64;
    /// `garage.cpp:80`, `home_ui.cpp:29`, `home_world.cpp:87`, `open_access.cpp:78`, `sprint.cpp:76`, `companion/cp_natives.h:18`, `leonida/vicehook_dyn.h:135` — full hash `0x6C660BB25792A0F9`
    N_GET_ENTITY_COORDS = 0x6C660BB25792A0F9u64;
    /// `companion/cp_natives.h:311` — full hash `0xA44F6468DBED263F`
    N_GET_ENTITY_FORWARD_VECTOR = 0xA44F6468DBED263Fu64;
    /// `open_access.cpp:88`, `companion/natives.cpp:69` — full hash `0x2B1050F111FB3F50`
    N_GET_ENTITY_FROM_ITEM = 0x2B1050F111FB3F50u64;
    /// `home_world.cpp:89`, `sprint.cpp:78`, `companion/cp_natives.h:19`, `leonida/vicehook_dyn.h:136` — full hash `0x91D0AAF83DCF226A`
    N_GET_ENTITY_HEADING = 0x91D0AAF83DCF226Au64;
    /// `attrs.cpp:28`, `companion/cp_natives.h:85` — full hash `0x158C3F087DC97878`
    N_GET_ENTITY_HEALTH = 0x158C3F087DC97878u64;
    /// `home_world.cpp:100`, `companion/cp_natives.h:214` — full hash `0x92E8F3C3EA28A89F`
    N_GET_ENTITY_MAX_HEALTH = 0x92E8F3C3EA28A89Fu64;
    /// `garage.cpp:83`, `home_world.cpp:91`, `plugin.cpp:1050`, `companion/cp_natives.h:107` — full hash `0x6DEF2C9A2589560C`
    N_GET_ENTITY_MODEL = 0x6DEF2C9A2589560Cu64;
    /// `companion/cp_natives.h:15` — full hash `0xF47CF152597E83EE`
    N_GET_ENTITY_PLAYER_IS_FREE_AIMING_AT = 0xF47CF152597E83EEu64;
    /// `plugin.cpp:1053` — full hash `0x05DB53CE80F94EE6`
    N_GET_ENTITY_RENDER_TARGET_ID = 0x05DB53CE80F94EE6u64;
    /// `home_world.cpp:92`, `leonida/vicehook_dyn.h:137` — full hash `0x5ACC207E04945AEF`
    N_GET_ENTITY_SPEED = 0x5ACC207E04945AEFu64;
    /// `companion/cp_natives.h:259` — full hash `0xC876053467457493`
    N_GET_EQUIPPED_OUTFIT_FOR_PED = 0xC876053467457493u64;
    /// `plugin.cpp:1059`, `companion/cp_natives.h:10` — full hash `0x030EFF3E882056A7`
    N_GET_FRAME_COUNT = 0x030EFF3E882056A7u64;
    /// `companion/cp_natives.h:290`, `leonida/vicehook_dyn.h:138` — full hash `0xA7D6A859FDAD2D4A`
    N_GET_GAMEPLAY_CAM_ROT = 0xA7D6A859FDAD2D4Au64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x582C0998B0981713`
    N_GET_GAME_TIMER = 0x582C0998B0981713u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x41605FF979625534`
    N_GET_GPS_BLIP_ROUTE_FOUND = 0x41605FF979625534u64;
    /// `leonida/vicehook_dyn.h:145` — full hash `0x9CE61954D5D63565`
    N_GET_GROUND_Z_AND_NORMAL = 0x9CE61954D5D63565u64;
    /// `companion/cp_natives.h:72` — full hash `0x9CE61954D5D63565`
    N_GET_GROUND_Z_AND_NORMAL_FOR_3D_COORD = 0x9CE61954D5D63565u64;
    /// `companion/cp_natives.h:77` — full hash `0x36D40BF6D8EA1B16`
    N_GET_HASH_KEY = 0x36D40BF6D8EA1B16u64;
    /// `companion/cp_natives.h:118` — full hash `0x9410969FAAADA3CB`
    N_GET_ID_OF_THIS_THREAD = 0x9410969FAAADA3CBu64;
    /// `open_access.cpp:87` — full hash `0xF05489EDD8A5D1D3`
    N_GET_INDEXED_ITEM = 0xF05489EDD8A5D1D3u64;
    /// `companion/natives.cpp:64` — full hash `0xF05489EDD8A5D1D3` — GET_INDEXED_ITEM_IN_ITEMSET(index, itemset)
    N_GET_INDEXED_ITEM_IN_ITEMSET = 0xF05489EDD8A5D1D3u64;
    /// `home_ui.cpp:28` — full hash `0xA3B96F8F322C9361`
    N_GET_INTERIOR_AT_COORDS = 0xA3B96F8F322C9361u64;
    /// `companion/natives.cpp:766` — full hash `0xA89B909E4BE89767`
    N_GET_INTERIOR_FROM_ENTITY = 0xA89B909E4BE89767u64;
    /// `companion/cp_natives.h:325` — full hash `0x0BAB99D665EFF0E3`
    N_GET_IS_ANIMAL = 0x0BAB99D665EFF0E3u64;
    /// `vicehook-0.27.0/inc/natives.h:4818` — full hash `0x9351E011CE38F58E` —
    /// `_GET_PERSCHAR_PED_INDEX(Entity) -> Entity` (Heavy Weight `whoOf`, `heavy_weight.cpp:771-784`)
    N_GET_PERSCHAR_PED_INDEX = 0x9351E011CE38F58Eu64;
    /// `sprint.cpp:83`, `companion/cp_natives.h:143` — full hash `0x6F9A64F38E2B40A7`
    N_GET_IS_LOADING_SCREEN_ACTIVE = 0x6F9A64F38E2B40A7u64;
    /// `companion/cp_natives.h:332` — full hash `0x3855BEAA4F89FCCE`
    N_GET_IS_TASK_ACTIVE = 0x3855BEAA4F89FCCEu64;
    /// `open_access.cpp:86` — full hash `0x539FE756AA0D1C8A`
    N_GET_ITEMSET_SIZE = 0x539FE756AA0D1C8Au64;
    /// `companion/natives.cpp:704` — full hash `0x897996699400483D`
    N_GET_LAST_PLAYED_SPEECH_FOR_PED = 0x897996699400483Du64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x67AB7A0838693A63`
    N_GET_LIGHTS_STATE = 0x67AB7A0838693A63u64;
    /// `companion/cp_natives.h:40` — full hash `0xED6802C6E75C1611`
    N_GET_MELEE_TARGET_FOR_PED = 0xED6802C6E75C1611u64;
    /// `plugin.cpp:1047` — full hash `0xC9C4698B309482AE`
    N_GET_MOBILE_PHONE_MODEL_FOR_PED = 0xC9C4698B309482AEu64;
    /// `companion/cp_natives.h:109` — full hash `0x5E5F5D677AF55278`
    N_GET_NUMBER_OF_STREAMING_REQUESTS = 0x5E5F5D677AF55278u64;
    /// `companion/cp_natives.h:80` — full hash `0xD3651963B68394E5`
    N_GET_OFFSET_FROM_ENTITY_GIVEN_WORLD_COORDS = 0xD3651963B68394E5u64;
    /// `companion/cp_natives.h:24` — full hash `0x4F1ED7B7E7660CD7`
    N_GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS = 0x4F1ED7B7E7660CD7u64;
    /// `attrs.cpp:25` — full hash `0xDA47D31E9BE29968`
    N_GET_PARTNER_PED = 0xDA47D31E9BE29968u64;
    /// `companion/cp_natives.h:71` — full hash `0x41A551CEC0BD72F7`
    N_GET_PED_BONE_INDEX = 0x41A551CEC0BD72F7u64;
    /// `companion/cp_natives.h:240` — full hash `0x91D61B1C33D4DFA6`
    N_GET_PED_COMBAT_ATTRIBUTE = 0x91D61B1C33D4DFA6u64;
    /// `companion/cp_natives.h:242` — full hash `0x03514C0A2156DBED`
    N_GET_PED_COMBAT_MOVEMENT = 0x03514C0A2156DBEDu64;
    /// `companion/cp_natives.h:243` — full hash `0x2471D05F0626080D`
    N_GET_PED_COMBAT_RANGE = 0x2471D05F0626080Du64;
    /// `sprint.cpp:74`, `companion/cp_natives.h:241` — full hash `0x376D4AEC811ACEE7`
    N_GET_PED_CONFIG_FLAG = 0x376D4AEC811ACEE7u64;
    /// `companion/cp_natives.h:307` — full hash `0xA8FED2547BDA3A0F`
    N_GET_PED_CURRENT_HELD_WEAPON = 0xA8FED2547BDA3A0Fu64;
    /// `companion/cp_natives.h:331` — full hash `0x9DD62CE82F48514A` — nativedb: guide
    N_GET_PED_GRAPPLER = 0x9DD62CE82F48514Au64;
    /// `companion/cp_natives.h:329` — full hash `0x68E5597FDCEE0EA2`
    N_GET_PED_GRAPPLE_STATE = 0x68E5597FDCEE0EA2u64;
    /// `companion/cp_natives.h:330` — full hash `0xF0290C1C8AC4EA52` — nativedb: guide
    N_GET_PED_GRAPPLE_STYLE = 0xF0290C1C8AC4EA52u64;
    /// `companion/cp_natives.h:244` — full hash `0x4507736D2852C381`
    N_GET_PED_INTERACTION_PERSONALITY = 0x4507736D2852C381u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x8F49AC9944BF22DD`
    N_GET_PED_IN_VEHICLE_SEAT = 0x8F49AC9944BF22DDu64;
    /// `companion/cp_natives.h:328` — full hash `0x4A74FBEAC42030DA`
    N_GET_PED_IS_BEING_GRAPPLED = 0x4A74FBEAC42030DAu64;
    /// `companion/cp_natives.h:327` — full hash `0xEE449C98F1661C40`
    N_GET_PED_IS_GRAPPLING = 0xEE449C98F1661C40u64;
    /// `attrs.cpp:36` — full hash `0x9B2B5774602469A3`
    N_GET_PED_MAX_ARMOUR_BODY_PART = 0x9B2B5774602469A3u64;
    /// `attrs.cpp:30` — full hash `0x17CDB10CB8FF5BE9`
    N_GET_PED_MAX_HEALTH = 0x17CDB10CB8FF5BE9u64;
    /// `attrs.cpp:34` — full hash `0x49EC11AA34BD501D`
    N_GET_PED_MAX_STAMINA = 0x49EC11AA34BD501Du64;
    /// `companion/cp_natives.h:324` — full hash `0x8173B594DC070A03`
    N_GET_PED_NEARBY_PEDS = 0x8173B594DC070A03u64;
    /// `companion/cp_natives.h:31` — full hash `0x9D26A0FB82422FB7`
    N_GET_PED_RELATIONSHIP_GROUP_HASH = 0x9D26A0FB82422FB7u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x147B8D736C3749B2`
    N_GET_PED_SOURCE_OF_DEATH = 0x147B8D736C3749B2u64;
    /// `attrs.cpp:33`, `companion/hud_vis.cpp:32` — full hash `0x76C5574A88A5E358` — kPedStamina // _GET_PED_STAMINA
    N_GET_PED_STAMINA = 0x76C5574A88A5E358u64;
    /// `attrs.cpp:35` — full hash `0x6FC6758E4241EB7C`
    N_GET_PED_TOTAL_ARMOUR = 0x6FC6758E4241EB7Cu64;
    /// `attrs.cpp:26` — full hash `0x6BB683FC651CCE47`
    N_GET_PLAYER_CHARACTER_HASH = 0x6BB683FC651CCE47u64;
    /// `companion/cp_natives.h:32` — full hash `0xCF9B81F4F8A39054`
    N_GET_PLAYER_GROUP = 0xCF9B81F4F8A39054u64;
    /// `companion/cp_natives.h:9` — full hash `0x26A8372BB81C7A4F`
    N_GET_PLAYER_INDEX = 0x26A8372BB81C7A4Fu64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x2DFE46C8D8A0DAA1`
    N_GET_PLAYER_PED = 0x2DFE46C8D8A0DAA1u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x3F95236C1750883B`
    N_GET_PLAYER_RADIO_STATION_INDEX = 0x3F95236C1750883Bu64;
    /// `companion/cp_natives.h:16` — full hash `0x6637598F5199C222`
    N_GET_PLAYER_TARGET_ENTITY = 0x6637598F5199C222u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0xF6740262543ACD06`
    N_GET_PLAYER_WANTED_LEVEL = 0xF6740262543ACD06u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0xDDEDEFC91E014B73`
    N_GET_POSITION_BY_SIDE_OF_ROAD_USING_HEADING = 0xDDEDEFC91E014B73u64;
    /// `companion/cp_natives.h:252` — full hash `0xF1508EDE145A52C5`
    N_GET_RELATIONSHIP_BETWEEN_PEDS = 0xF1508EDE145A52C5u64;
    /// `attrs.cpp:57` — full hash `0x1042FF45EADB37E1`
    N_GET_RELATIONSHIP_TIER = 0x1042FF45EADB37E1u64;
    /// `attrs.cpp:56` — full hash `0x90E741FD01D39097`
    N_GET_RELATIONSHIP_VALUE = 0x90E741FD01D39097u64;
    /// `companion/cp_natives.h:73` — full hash `0x75BE663549E37178`
    N_GET_SAFE_COORD_FOR_PED = 0x75BE663549E37178u64;
    /// `companion/cp_natives.h:281` — full hash `0xDE9F8FD657BAD22C`
    N_GET_SCENARIO_POINT_COORDS = 0xDE9F8FD657BAD22Cu64;
    /// `companion/cp_natives.h:323` — full hash `0x3374F13934AF2850`
    N_GET_SCREEN_COORD_FROM_WORLD_COORD = 0x3374F13934AF2850u64;
    /// `home_world.cpp:107` — full hash `0xAEF704E212175383`
    N_GET_SHAPETEST_RESULT = 0xAEF704E212175383u64;
    /// `attrs.cpp:52` — full hash `0x8E7E5529D775CC9F`
    N_GET_STORY_CHAR_TEMPERAMENT_CONDITION = 0x8E7E5529D775CC9Fu64;
    /// `attrs.cpp:51` — full hash `0x6FD083FFCF8D1155`
    N_GET_STORY_CHAR_TEMPERAMENT_LEVEL = 0x6FD083FFCF8D1155u64;
    /// `attrs.cpp:50` — full hash `0xDBC5FD94E329B1B7`
    N_GET_STORY_CHAR_TEMPERAMENT_VALUE = 0xDBC5FD94E329B1B7u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x81CC3E91BDEEC47A`
    N_GET_VEHICLE_BODY_HEALTH = 0x81CC3E91BDEEC47Au64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x00C5E83C65A878C9`
    N_GET_VEHICLE_MODEL_NUMBER_OF_SEATS = 0x00C5E83C65A878C9u64;
    /// `garage.cpp:88`, `home_world.cpp:95`, `companion/cp_natives.h:26`, `leonida/vicehook_dyn.h:140` — full hash `0xE5D157829F6B52FE`
    N_GET_VEHICLE_PED_IS_USING = 0xE5D157829F6B52FEu64;
    /// `leonida/vicehook_dyn.h:147` — full hash `0x5D9D3FC0230C96F5` — (Vector3, float*) -> BOOL
    N_GET_WATER_HEIGHT_NO_WAVES = 0x5D9D3FC0230C96F5u64;
    /// `leonida/vicehook_dyn.h:149` — full hash `0x3C0878C4D64CF2F8`
    N_GET_WAYPOINT_COORDS = 0x3C0878C4D64CF2F8u64;
    /// `companion/cp_natives.h:309` — full hash `0xAE6600DA1235EB35`
    N_GET_WEAPONTYPE_GROUP = 0xAE6600DA1235EB35u64;
    /// `companion/cp_natives.h:79` — full hash `0xCB97E35A7D305AF1`
    N_GET_WORLD_POSITION_OF_ENTITY_BONE = 0xCB97E35A7D305AF1u64;
    /// `companion/cp_natives.h:75` — full hash `0xFF64BF35D8009017`
    N_HAS_ANIM_DICT_LOADED = 0xFF64BF35D8009017u64;
    /// `leonida/vicehook_dyn.h:144` — full hash `0xAD4630A3414E9FF6`
    N_HAS_COLLISION_LOADED_AROUND_ENT = 0xAD4630A3414E9FF6u64;
    /// `companion/cp_natives.h:140` — full hash `0xEEBC537984918413`
    N_HAS_ENTITY_BEEN_DAMAGED_BY_ENTITY = 0xEEBC537984918413u64;
    /// `companion/cp_natives.h:95` — full hash `0x622A2E49ED7C4747`
    N_HAS_MODEL_LOADED = 0x622A2E49ED7C4747u64;
    /// `companion/cp_natives.h:267` — full hash `0x770BD74372134FD0`
    N_HAS_PED_GOT_WEAPON = 0x770BD74372134FD0u64;
    /// `sprint.cpp:812` — full hash `0xF9D89F596FC8A650`
    N_INITIATE_SCREEN_FADE_OUT = 0xF9D89F596FC8A650u64;
    /// `leonida/vicehook_dyn.h:184` — full hash `0x1D700EA3D8997483`
    N_INVENTORY_GET_CHARACTER_ID = 0x1D700EA3D8997483u64;
    /// `leonida/vicehook_dyn.h:183` — full hash `0x5C09919CEC2DCB5D`
    N_INVENTORY_GET_ID_FROM_PED = 0x5C09919CEC2DCB5Du64;
    /// `leonida/vicehook_dyn.h:185` — full hash `0x0368842118780FA2`
    N_INVENTORY_GET_ITEM_COUNT = 0x0368842118780FA2u64;
    /// `companion/hud_vis.cpp:31` — full hash `0x46F61F889670BA90` — kAimCamActive // IS_AIM_CAM_ACTIVE
    N_IS_AIM_CAM_ACTIVE = 0x46F61F889670BA90u64;
    /// `companion/natives.cpp:687` — full hash `0xA05C61368D6F8DCA`
    N_IS_ANY_SPEECH_PLAYING = 0xA05C61368D6F8DCAu64;
    /// `leonida/vicehook_dyn.h:156` — full hash `0xE140157F368C1995`
    N_IS_CINEMATIC_IDLE_CAM_RENDERING = 0xE140157F368C1995u64;
    /// `leonida/vicehook_dyn.h:163` — full hash `0x6A8DA5B50C5DE432`
    N_IS_CONTROL_PRESSED = 0x6A8DA5B50C5DE432u64;
    /// `home_world.cpp:96`, `open_access.cpp:79` — full hash `0x5C8A0210F5D85AB9`
    N_IS_ENTITY_AN_OBJECT = 0x5C8A0210F5D85AB9u64;
    /// `companion/cp_natives.h:65` — full hash `0x40A63F48119529C5`
    N_IS_ENTITY_ATTACHED = 0x40A63F48119529C5u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0xB24B442EEC7E6F09`
    N_IS_ENTITY_A_MISSION_ENTITY = 0xB24B442EEC7E6F09u64;
    /// `companion/cp_natives.h:61` — full hash `0xD225B15A307E896E`
    N_IS_ENTITY_A_PED = 0xD225B15A307E896Eu64;
    /// `companion/cp_natives.h:23` — full hash `0x18AFB44582A4E077`
    N_IS_ENTITY_DEAD = 0x18AFB44582A4E077u64;
    /// `companion/cp_natives.h:103` — full hash `0x272487E09EC3EA2A`
    N_IS_ENTITY_ON_SCREEN = 0x272487E09EC3EA2Au64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0xB3C37BDC65DCFB59`
    N_IS_ENTITY_TOUCHING_ENTITY = 0xB3C37BDC65DCFB59u64;
    /// `home_world.cpp:97`, `companion/cp_natives.h:101` — full hash `0x805BFB3500369134`
    N_IS_ENTITY_VISIBLE = 0x805BFB3500369134u64;
    /// `companion/cp_natives.h:102` — full hash `0x1880CDE50DEC38DB`
    N_IS_ENTITY_VISIBLE_TO_SCRIPT = 0x1880CDE50DEC38DBu64;
    /// `companion/hud_vis.cpp:30` — full hash `0xB7CB1BED799F158E` — kGameplayCamRendering // IS_GAMEPLAY_CAM_RENDERING
    N_IS_GAMEPLAY_CAM_RENDERING = 0xB7CB1BED799F158Eu64;
    /// `open_access.cpp:83` — full hash `0xAC10A3892CF89A2E`
    N_IS_ITEMSET_VALID = 0xAC10A3892CF89A2Eu64;
    /// `open_access.cpp:92` — full hash `0x3ADEA79DDF95AD81`
    N_IS_LOCKED_DOOR = 0x3ADEA79DDF95AD81u64;
    /// `companion/cp_natives.h:94` — full hash `0x8E930071290C4928`
    N_IS_MODEL_IN_CDIMAGE = 0x8E930071290C4928u64;
    /// `companion/cp_natives.h:93` — full hash `0xF848F103C6D37271`
    N_IS_MODEL_VALID = 0xF848F103C6D37271u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x73934974EDACB3CB`
    N_IS_PED_A_PLAYER = 0x73934974EDACB3CBu64;
    /// `companion/cp_natives.h:320` — full hash `0x436EF97A8B1AA64C`
    N_IS_PED_CUFFED = 0x436EF97A8B1AA64Cu64;
    /// `home_world.cpp:94`, `sprint.cpp:81` — full hash `0x7736AFC7CCE82124`
    N_IS_PED_DEAD_OR_DYING = 0x7736AFC7CCE82124u64;
    /// `companion/cp_natives.h:317` — full hash `0xA912A57F27C6BAF8`
    N_IS_PED_FATALLY_INJURED = 0xA912A57F27C6BAF8u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0xC7E07B7D44331FF4`
    N_IS_PED_FLEEING = 0xC7E07B7D44331FF4u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x566D8862467FF9E2`
    N_IS_PED_HUMAN = 0x566D8862467FF9E2u64;
    /// `garage.cpp:87`, `home_world.cpp:93`, `sprint.cpp:80`, `companion/cp_natives.h:25` — full hash `0xE2DA35F466854298`
    N_IS_PED_IN_ANY_VEHICLE = 0xE2DA35F466854298u64;
    /// `companion/cp_natives.h:38` — full hash `0x9959D871B7A60E03`
    N_IS_PED_IN_COMBAT = 0x9959D871B7A60E03u64;
    /// `companion/cp_natives.h:326` — full hash `0xE152AEA6B1DF64D3`
    N_IS_PED_IN_MELEE_COMBAT = 0xE152AEA6B1DF64D3u64;
    /// `companion/cp_natives.h:59` — full hash `0xD86446245C11B5F8`
    N_IS_PED_IN_VEHICLE = 0xD86446245C11B5F8u64;
    /// `companion/cp_natives.h:318` — full hash `0xD91829BF21492ADE`
    N_IS_PED_IN_WRITHE = 0xD91829BF21492ADEu64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x4C80A64DFE011982`
    N_IS_PED_ON_FOOT = 0x4C80A64DFE011982u64;
    /// `companion/cp_natives.h:316` — full hash `0x8671A054988DD514`
    N_IS_PED_ON_VEHICLE = 0x8671A054988DD514u64;
    /// `companion/cp_natives.h:14` — full hash `0xA7E3A4AAB81B1688`
    N_IS_PED_RAGDOLL = 0xA7E3A4AAB81B1688u64;
    /// `companion/cp_natives.h:108` — full hash `0x273014C35F437051`
    N_IS_PED_READY_TO_RENDER = 0x273014C35F437051u64;
    /// `companion/cp_natives.h:41` — full hash `0xBCC0D32988ADA440`
    N_IS_PED_RESPONDING_TO_THREAT = 0xBCC0D32988ADA440u64;
    /// `leonida/vicehook_dyn.h:139` — full hash `0x124601077D955A79`
    N_IS_PED_SITTING_IN_ANY_VEHICLE = 0x124601077D955A79u64;
    /// `companion/cp_natives.h:257` — full hash `0xA837DD93CB2953EE`
    N_IS_PED_USING_SCENARIO_HASH = 0xA837DD93CB2953EEu64;
    /// `companion/cp_natives.h:11` — full hash `0xB41E31626C906982`
    N_IS_PLAYER_FREE_AIMING = 0xB41E31626C906982u64;
    /// `companion/cp_natives.h:12` — full hash `0x978EC2DA73983EE3`
    N_IS_PLAYER_FREE_AIMING_AT_ENTITY = 0x978EC2DA73983EE3u64;
    /// `open_access.cpp:90` — full hash `0xB462B7D1CCF5FD3E`
    N_IS_PROP_A_DOOR = 0xB462B7D1CCF5FD3Eu64;
    /// `attrs.cpp:63` — full hash `0x7FDE211BF54D8DD8`
    N_IS_PROTAGONIST_RELATIONSHIP_LEVEL_LOCKED = 0x7FDE211BF54D8DD8u64;
    /// `companion/cp_natives.h:142` — full hash `0x0430B50DC8065BD9`
    N_IS_SCREEN_FADED_IN = 0x0430B50DC8065BD9u64;
    /// `sprint.cpp:814`, `leonida/vicehook_dyn.h:154` — full hash `0x20D007B80AB8D37F`
    N_IS_SCREEN_FADED_OUT = 0x20D007B80AB8D37Fu64;
    /// `sprint.cpp:815` — full hash `0x184772FFFD0C6410`
    N_IS_SCREEN_FADING_OUT = 0x184772FFFD0C6410u64;
    /// `plugin.cpp:1058` — full hash `0x42128CC45D5AE796`
    N_IS_TEXTURE_IN_DICT = 0x42128CC45D5AE796u64;
    /// `companion/cp_natives.h:315` — full hash `0xA48BC4EA86630383` — 64-bit model key
    N_IS_THIS_MODEL_A_BOAT = 0xA48BC4EA86630383u64;
    /// `companion/cp_natives.h:58` — full hash `0x355B131B1FAD3E4E`
    N_IS_VEHICLE_SEAT_FREE = 0x355B131B1FAD3E4Eu64;
    /// `leonida/vicehook_dyn.h:148` — full hash `0x3954A11BDFD4E440`
    N_IS_WAYPOINT_ACTIVE = 0x3954A11BDFD4E440u64;
    /// `companion/cp_natives.h:266` — full hash `0xA30CCB4C6C838EE9`
    N_IS_WEAPON_VALID = 0xA30CCB4C6C838EE9u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x0CC0B6F6B3F609C7`
    N_PLAYER_ADD_ROUTE_TO_BLIP = 0x0CC0B6F6B3F609C7u64;
    /// `leonida/vicehook_dyn.h:166` — full hash `0xBE0F39BFDF49C015`
    N_PLAYER_ID = 0xBE0F39BFDF49C015u64;
    /// `attrs.cpp:24`, `garage.cpp:78`, `home_ui.cpp:25`, `home_world.cpp:85`, `open_access.cpp:76`, `plugin.cpp:1045`, `sprint.cpp:72`, `companion/cp_natives.h:8`, `leonida/vicehook_dyn.h:133` — full hash `0x6471F11FF69D8A77`
    N_PLAYER_PED_ID = 0x6471F11FF69D8A77u64;
    /// `attrs.cpp:46` — full hash `0xF646A4510EBC893F`
    N_PLAYER_SET_INFINITE_BREATH = 0xF646A4510EBC893Fu64;
    /// `attrs.cpp:47` — full hash `0x16CA1E254AE061BD`
    N_REFILL_BREATH = 0x16CA1E254AE061BDu64;
    /// `companion/cp_natives.h:262` — full hash `0x73D9CF64D8561193` — (outfit handle)
    N_RELEASE_OUTFIT = 0x73D9CF64D8561193u64;
    /// `blip.hpp:14` — full hash `0xB8555AB50D3C3625`
    N_REMOVE = 0xB8555AB50D3C3625u64;
    /// `companion/cp_natives.h:76` — full hash `0xAC5CC2B9B89CEBAF`
    N_REMOVE_ANIM_DICT = 0xAC5CC2B9B89CEBAFu64;
    /// `companion/cp_natives.h:89`, `leonida/vicehook_dyn.h:201` — full hash `0xB8555AB50D3C3625`
    N_REMOVE_BLIP = 0xB8555AB50D3C3625u64;
    /// `companion/cp_natives.h:34` — full hash `0x04EB943D128BFF80`
    N_REMOVE_PED_FROM_GROUP = 0x04EB943D128BFF80u64;
    /// `companion/cp_natives.h:74` — full hash `0xCDE06B4B579D5D52`
    N_REQUEST_ANIM_DICT = 0xCDE06B4B579D5D52u64;
    /// `attrs.cpp:64` — full hash `0x84760FFBBA83E5AF`
    N_REQUEST_AUTO_SAVE = 0x84760FFBBA83E5AFu64;
    /// `garage.cpp:90`, `sprint.cpp:82`, `companion/cp_natives.h:110`, `leonida/vicehook_dyn.h:143` — full hash `0x9D5FCC36F5C8DF0E`
    N_REQUEST_COLLISION_AT_COORD = 0x9D5FCC36F5C8DF0Eu64;
    /// `companion/cp_natives.h:96` — full hash `0x9DB903CF05D701C5`
    N_REQUEST_MODEL = 0x9DB903CF05D701C5u64;
    /// `companion/cp_natives.h:260` — full hash `0x0D705C30D6E46F42` — (ped, outfit, 0, task token) -> task
    N_REQUEST_OUTFIT_FROM_PED = 0x0D705C30D6E46F42u64;
    /// `open_access.cpp:93` — full hash `0x395269F19E3F424E`
    N_REQUEST_SET_DOOR_FLAGS = 0x395269F19E3F424Eu64;
    /// `companion/cp_natives.h:105` — full hash `0xB88626548BB4610B`
    N_RESET_ENTITY_ALPHA = 0xB88626548BB4610Bu64;
    /// `attrs.cpp:38`, `home_world.cpp:101` — full hash `0x76405DE098A97F2F`
    N_RESTORE_PED_STAMINA = 0x76405DE098A97F2Fu64;
    /// `sprint.cpp:813` — full hash `0x4CEEDCC24AA10604`
    N_REVOKE_SCREEN_FADE_OUT = 0x4CEEDCC24AA10604u64;
    /// `companion/cp_natives.h:87` — full hash `0x22BE8DAB99B9F212`
    N_SET_AI_MELEE_WEAPON_DAMAGE_MODIFIER = 0x22BE8DAB99B9F212u64;
    /// `attrs.cpp:49` — full hash `0xA2B82B1AA25ED1FD`
    N_SET_ATTRIBUTE_BASE_RANK = 0xA2B82B1AA25ED1FDu64;
    /// `leonida/vicehook_dyn.h:191` — full hash `0x1DC2B631B0098B0A`
    N_SET_BLIP_COORDS = 0x1DC2B631B0098B0Au64;
    /// `leonida/vicehook_dyn.h:199` — full hash `0xDDBB343E2839E45E`
    N_SET_BLIP_LABEL_KEY = 0xDDBB343E2839E45Eu64;
    /// `leonida/vicehook_dyn.h:197` — full hash `0xF812ADA38B08B2CD`
    N_SET_BLIP_SPRITE = 0xF812ADA38B08B2CDu64;
    /// `companion/cp_natives.h:27` — full hash `0x9268240B607556B2`
    N_SET_BLOCKING_OF_NON_TEMPORARY_EVENTS = 0x9268240B607556B2u64;
    /// `companion/cp_natives.h:35` — full hash `0x600638A24C4E34CB` — VI = ~swap GTA5
    N_SET_CAN_ATTACK_FRIENDLY = 0x600638A24C4E34CBu64;
    /// `companion/cp_natives.h:268` — full hash `0xAB6883F352096D4D`
    N_SET_CURRENT_PED_WEAPON = 0xAB6883F352096D4Du64;
    /// `open_access.cpp:95` — full hash `0x0D3F1ADC72DBF7CB`
    N_SET_DOOR_ACCESS_TYPE = 0x0D3F1ADC72DBF7CBu64;
    /// `open_access.cpp:94` — full hash `0x1DE879FD25AF2169`
    N_SET_DOOR_LOCK_STATE = 0x1DE879FD25AF2169u64;
    /// `open_access.cpp:96` — full hash `0xD86113579EC79365`
    N_SET_DOOR_OPEN_RATIO = 0xD86113579EC79365u64;
    /// `companion/cp_natives.h:106` — full hash `0xE2618458F20896D4`
    N_SET_ENTITY_ALPHA = 0xE2618458F20896D4u64;
    /// `companion/cp_natives.h:20` — full hash `0xF7D1A79123E63D77`
    N_SET_ENTITY_AS_MISSION_ENTITY = 0xF7D1A79123E63D77u64;
    /// `garage.cpp:85` — full hash `0xE9D4698BB68E2D07`
    N_SET_ENTITY_AS_NO_LONGER_NEEDED = 0xE9D4698BB68E2D07u64;
    /// `companion/cp_natives.h:139` — full hash `0x79B61FEAF10E504E`
    N_SET_ENTITY_CAN_BE_DAMAGED_BY_RELATIONSHIP_GROUP = 0x79B61FEAF10E504Eu64;
    /// `companion/cp_natives.h:67` — full hash `0xF6BAC47309907DF6`
    N_SET_ENTITY_COLLISION = 0xF6BAC47309907DF6u64;
    /// `sprint.cpp:77`, `companion/cp_natives.h:68` — full hash `0xF9F5FD94F97BC258`
    N_SET_ENTITY_COORDS = 0xF9F5FD94F97BC258u64;
    /// `garage.cpp:81`, `home_ui.cpp:26`, `home_world.cpp:88`, `companion/cp_natives.h:69`, `leonida/vicehook_dyn.h:141` — full hash `0x53E25C7ADC65CCAE`
    N_SET_ENTITY_COORDS_NO_OFFSET = 0x53E25C7ADC65CCAEu64;
    /// `garage.cpp:82`, `home_ui.cpp:27`, `home_world.cpp:90`, `sprint.cpp:79`, `companion/cp_natives.h:70` — full hash `0xBA3B9AE430D463F9`
    N_SET_ENTITY_HEADING = 0xBA3B9AE430D463F9u64;
    /// `attrs.cpp:29`, `home_world.cpp:99`, `companion/cp_natives.h:86` — full hash `0x742054EA53D89812`
    N_SET_ENTITY_HEALTH = 0x742054EA53D89812u64;
    /// `attrs.cpp:32`, `companion/cp_natives.h:21` — full hash `0x3BD903475A3C78C9`
    N_SET_ENTITY_INVINCIBLE = 0x3BD903475A3C78C9u64;
    /// `companion/cp_natives.h:81` — full hash `0x7DDC3C721FC840F9`
    N_SET_ENTITY_NO_COLLISION_ENTITY = 0x7DDC3C721FC840F9u64;
    /// `leonida/vicehook_dyn.h:146` — full hash `0x91692E90E3664484` — (Entity, Vector3)
    N_SET_ENTITY_VELOCITY = 0x91692E90E3664484u64;
    /// `companion/cp_natives.h:100` — full hash `0x37B27ED0E86B4B03`
    N_SET_ENTITY_VISIBLE = 0x37B27ED0E86B4B03u64;
    /// `attrs.cpp:39` — full hash `0x57C5EAAF21E4E6F8`
    N_SET_HEALTH_RECHARGE_MULTIPLIER = 0x57C5EAAF21E4E6F8u64;
    /// `attrs.cpp:40` — full hash `0xDAF07979EB8FCFB3`
    N_SET_MAX_HEALTH_RECHARGE_PERCENT = 0xDAF07979EB8FCFB3u64;
    /// `companion/cp_natives.h:97` — full hash `0xD742B065B5269106`
    N_SET_MODEL_AS_NO_LONGER_NEEDED = 0xD742B065B5269106u64;
    /// `leonida/vicehook_dyn.h:153` — full hash `0x43D5F41AED047FF0`
    N_SET_NEW_WAYPOINT_AT_COORD = 0x43D5F41AED047FF0u64;
    /// `companion/cp_natives.h:33` — full hash `0x9A24CE4A60CB7F01`
    N_SET_PED_AS_GROUP_MEMBER = 0x9A24CE4A60CB7F01u64;
    /// `companion/cp_natives.h:37` — full hash `0x7FAEC5529C0A7083`
    N_SET_PED_CAN_BE_TARGETTED = 0x7FAEC5529C0A7083u64;
    /// `companion/cp_natives.h:36` — full hash `0x1F7C9589994A848D`
    N_SET_PED_CAN_BE_TARGETTED_BY_PLAYER = 0x1F7C9589994A848Du64;
    /// `companion/cp_natives.h:78` — full hash `0xA95AB1D54ED7C88F`
    N_SET_PED_CAN_RAGDOLL = 0xA95AB1D54ED7C88Fu64;
    /// `companion/cp_natives.h:83` — full hash `0xC94D0257389DD3F2`
    N_SET_PED_COMBAT_ABILITY = 0xC94D0257389DD3F2u64;
    /// `companion/cp_natives.h:84` — full hash `0xF86A1FE660886B8C`
    N_SET_PED_COMBAT_ATTRIBUTES = 0xF86A1FE660886B8Cu64;
    /// `sprint.cpp:75` — full hash `0x40BE3B9CE6EC01B3`
    N_SET_PED_CONFIG_FLAG = 0x40BE3B9CE6EC01B3u64;
    /// `companion/cp_natives.h:113` — full hash `0x2D1DB6A23A7663B3` — Ped (weak)
    N_SET_PED_DEFAULT_COMPONENT_VARIATION = 0x2D1DB6A23A7663B3u64;
    /// `garage.cpp:89`, `companion/cp_natives.h:57` — full hash `0x61E3F9C208A4F29D`
    N_SET_PED_INTO_VEHICLE = 0x61E3F9C208A4F29Du64;
    /// `companion/cp_natives.h:271` — full hash `0x900601423C690A47`
    N_SET_PED_LEG_IK_MODE = 0x900601423C690A47u64;
    /// `attrs.cpp:31` — full hash `0xB0CBE62C0A09C873`
    N_SET_PED_MAX_HEALTH = 0xB0CBE62C0A09C873u64;
    /// `companion/cp_natives.h:44` — full hash `0x5AF5C62EF7A407F0`
    N_SET_PED_MOVE_RATE_OVERRIDE = 0x5AF5C62EF7A407F0u64;
    /// `companion/cp_natives.h:42` — full hash `0xACC25696A15377DC`
    N_SET_PED_OWNS_ANIMAL = 0xACC25696A15377DCu64;
    /// `companion/cp_natives.h:112` — full hash `0x55B556B1A49A69CE` — Ped + i32
    N_SET_PED_RANDOM_COMPONENT_VARIATION = 0x55B556B1A49A69CEu64;
    /// `companion/cp_natives.h:29` — full hash `0xAE786617524C0DF9`
    N_SET_PED_RELATIONSHIP_GROUP_DEFAULT_HASH = 0xAE786617524C0DF9u64;
    /// `companion/cp_natives.h:28` — full hash `0x7D62226D37F58B53`
    N_SET_PED_RELATIONSHIP_GROUP_HASH = 0x7D62226D37F58B53u64;
    /// `companion/cp_natives.h:288` — full hash `0xB0D524675C56D663`
    N_SET_PED_SHOULD_PLAY_NORMAL_SCENARIO_EXIT = 0xB0D524675C56D663u64;
    /// `companion/cp_natives.h:286` — full hash `0x6D68EE83B9C7FCBD`
    N_SET_PED_SHOULD_PLAY_QUICK_SCENARIO_EXIT = 0x6D68EE83B9C7FCBDu64;
    /// `attrs.cpp:43` — full hash `0xB47AFE1F79A7F3AB`
    N_SET_PLAYER_HEALTH_BOOST_ACTIVE = 0xB47AFE1F79A7F3ABu64;
    /// `attrs.cpp:45` — full hash `0x21568C7116B0B85B`
    N_SET_PLAYER_SPECIAL_ABILITY_BOOST_ACTIVE = 0x21568C7116B0B85Bu64;
    /// `attrs.cpp:44` — full hash `0x5C7300FDB87C96D6`
    N_SET_PLAYER_STAMINA_BOOST_ACTIVE = 0x5C7300FDB87C96D6u64;
    /// `companion/cp_natives.h:30` — full hash `0xC8A5C85240DA1476`
    N_SET_RELATIONSHIP_BETWEEN_GROUPS = 0xC8A5C85240DA1476u64;
    /// `attrs.cpp:58` — full hash `0xE511D254B392363D`
    N_SET_RELATIONSHIP_VALUE = 0xE511D254B392363Du64;
    /// `attrs.cpp:59` — full hash `0x2A5FB5EBF1CD7145`
    N_SET_RELATIONSHIP_VALUE_LOWER_BOUND = 0x2A5FB5EBF1CD7145u64;
    /// `attrs.cpp:60` — full hash `0xB73A05ABFF4ED420`
    N_SET_RELATIONSHIP_VALUE_UPPER_BOUND = 0xB73A05ABFF4ED420u64;
    /// `blip.hpp:12` — full hash `0x84D05DA82C78BBE9`
    N_SET_SCALE = 0x84D05DA82C78BBE9u64;
    /// `blip.hpp:11` — full hash `0xF812ADA38B08B2CD`
    N_SET_SPRITE = 0xF812ADA38B08B2CDu64;
    /// `attrs.cpp:41` — full hash `0x7A276DB410A5C2DD`
    N_SET_STAMINA_DEPLETION_MULT = 0x7A276DB410A5C2DDu64;
    /// `attrs.cpp:42` — full hash `0xC5754B5BCBA36066`
    N_SET_STAMINA_RECHARGE_MULT = 0xC5754B5BCBA36066u64;
    /// `attrs.cpp:53` — full hash `0xB99BA0E3611EFFBB`
    N_SET_STORY_CHAR_TEMPERAMENT_CONDITION = 0xB99BA0E3611EFFBBu64;
    /// `attrs.cpp:54` — full hash `0x4FA3A918D3A62600`
    N_SET_STORY_CHAR_TEMPERAMENT_VALUE = 0x4FA3A918D3A62600u64;
    /// `plugin.cpp:1055` — full hash `0xD72A98A81AAF321E`
    N_SET_TEXT_RENDER_ID = 0xD72A98A81AAF321Eu64;
    /// `open_access.cpp:89` — full hash `0x4FE6BB85FEA33ED6`
    N_SET_UNAVAILABLE_CONTENT_LOCATION = 0x4FE6BB85FEA33ED6u64;
    /// `leonida/vicehook_dyn.h:150` — full hash `0xFDF2CBC60573BE17`
    N_SET_WAYPOINT_OFF = 0xFDF2CBC60573BE17u64;
    /// `home_world.cpp:106` — full hash `0x5CE1AA79C886F927`
    N_START_SHAPETEST = 0x5CE1AA79C886F927u64;
    /// `leonida/vicehook_dyn.h:178` — full hash `0x518C0B70EE4A192D`
    N_STAT_ID_GET_BOOL = 0x518C0B70EE4A192Du64;
    /// `leonida/vicehook_dyn.h:180` — full hash `0x63953AB228519363`
    N_STAT_ID_GET_FLOAT = 0x63953AB228519363u64;
    /// `leonida/vicehook_dyn.h:179` — full hash `0x37FD10C1898043D5`
    N_STAT_ID_GET_INT = 0x37FD10C1898043D5u64;
    /// `leonida/vicehook_dyn.h:177` — full hash `0xE368BC003B701E68`
    N_STAT_ID_IS_VALID = 0xE368BC003B701E68u64;
    /// `companion/natives.cpp:692` — full hash `0x90F124F047413F35`
    N_STOP_CURRENT_PLAYING_AMBIENT_SPEECH = 0x90F124F047413F35u64;
    /// `companion/natives.cpp:692` — full hash `0x907E26F2862D0F19`
    N_STOP_CURRENT_PLAYING_SPEECH = 0x907E26F2862D0F19u64;
    /// `companion/natives.cpp:680` — full hash `0xAADF1C2C629B28BF`
    N_STOP_PED_SPEAKING = 0xAADF1C2C629B28BFu64;
    /// `leonida/gps_route.h:17` — full hash `0xFD65655FBAC675BE`
    N_STOP_ROUTE_IN_GPS_SLOT = 0xFD65655FBAC675BEu64;
    /// `companion/cp_natives.h:298` — full hash `0xC94D0C0D7C403E07`
    N_TASK_BARK = 0xC94D0C0D7C403E07u64;
    /// `companion/cp_natives.h:53` — full hash `0x30660C9711C55BEB`
    N_TASK_COMBAT_ANIMAL_CHARGE_PED = 0x30660C9711C55BEBu64;
    /// `companion/cp_natives.h:52` — full hash `0xF8453B7B0E991B7B`
    N_TASK_COMBAT_PED = 0xF8453B7B0E991B7Bu64;
    /// `companion/cp_natives.h:54` — full hash `0xB92F63573DF1AF55`
    N_TASK_ENTER_VEHICLE = 0xB92F63573DF1AF55u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x9202831602BAE8A5`
    N_TASK_FLEE_PED = 0x9202831602BAE8A5u64;
    /// `companion/cp_natives.h:47` — full hash `0xCA847381CFB51BD1`
    N_TASK_FOLLOW_TO_OFFSET_OF_ENTITY = 0xCA847381CFB51BD1u64;
    /// `companion/cp_natives.h:312` — full hash `0x8705C177A43BB734`
    N_TASK_GO_TO_COORD_ANY_MEANS = 0x8705C177A43BB734u64;
    /// `companion/cp_natives.h:48` — full hash `0x14F2E77D95F8EDBA`
    N_TASK_GO_TO_ENTITY = 0x14F2E77D95F8EDBAu64;
    /// `companion/cp_natives.h:238` — full hash `0x310515848865D005`
    N_TASK_GRAPPLE = 0x310515848865D005u64;
    /// `companion/cp_natives.h:13` — full hash `0xF5B6A5D706FBD80F`
    N_TASK_KNOCKED_OUT = 0xF5B6A5D706FBD80Fu64;
    /// `companion/cp_natives.h:55` — full hash `0xC090DDB8AFB2AB20`
    N_TASK_LEAVE_ANY_VEHICLE = 0xC090DDB8AFB2AB20u64;
    /// `companion/cp_natives.h:56` — full hash `0x5B6F41FD2C24319E`
    N_TASK_LEAVE_VEHICLE = 0x5B6F41FD2C24319Eu64;
    /// `companion/cp_natives.h:49` — full hash `0x126CE6A66E641EC1`
    N_TASK_STAND_STILL = 0x126CE6A66E641EC1u64;
    /// `home_world.cpp:103` — full hash `0xCB50C32EB2E09E03`
    N_TASK_START_SCENARIO_AT_POSITION = 0xCB50C32EB2E09E03u64;
    /// `companion/cp_natives.h:256` — full hash `0xEDD6EAB0ADB4ABC9`
    N_TASK_START_SCENARIO_IN_PLACE_HASH = 0xEDD6EAB0ADB4ABC9u64;
    /// `companion/cp_natives.h:299` — full hash `0xEEACAC53A52DC2BF`
    N_TASK_TURN_PED_TO_FACE_ENTITY = 0xEEACAC53A52DC2BFu64;
    /// `companion/cp_natives.h:283` — full hash `0xB4957DE3332519CD`
    N_TASK_USE_SCENARIO_POINT = 0xB4957DE3332519CDu64;
    /// `companion/cp_natives.h:51` — full hash `0x5C5F0CEA1FABCB93`
    N_TASK_WANDER_IN_AREA = 0x5C5F0CEA1FABCB93u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0xD8B095E444631F88`
    N_TASK_WANDER_STANDARD = 0xD8B095E444631F88u64;
    /// `plugin.cpp:1054` — full hash `0x8322B5196D98C143`
    N_UPDATE_RENDER_TARGET_ON_ENTITY = 0x8322B5196D98C143u64;
    /// `attrs.cpp:65` — full hash `0x5649534543415331`
    N_VISE_ADD_CASH = 0x5649534543415331u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x564953454F424A30`
    N_VISE_CLEAR_OBJECTIVE = 0x564953454F424A30u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x5649534550454431`
    N_VISE_CREATE_PED = 0x5649534550454431u64;
    /// `vise/core/include/vise/vehicle_create.hpp` — full hash `0x5649534543525631` ("VISECRV1")
    N_VISE_CREATE_VEHICLE = 0x5649534543525631u64;
    /// `vise/sdk/include/vise_natives.hpp` — full hash `0x564953454F424A31`
    N_VISE_SHOW_OBJECTIVE = 0x564953454F424A31u64;
    /// `leonida/gps_route.h:15` — full hash `0x5649534547505332`
    N_VISE_START_GPS_ROUTE_TO_BLIP = 0x5649534547505332u64;
    /// `companion/cp_natives.h:90` — full hash `0x84FAC91ED5FE7B56`
    N_VI_CREATE_PED_ASYNC = 0x84FAC91ED5FE7B56u64;
    /// `companion/cp_natives.h:92` — full hash `0x0565F19B487129C6`
    N_VI_CREATE_PED_ASYNC_V2 = 0x0565F19B487129C6u64;
    /// `companion/cp_natives.h:269` — full hash `0xF6B90B9A3B4F8493`
    N_VI_GIVE_ITEM_TO_PED_ASYNC = 0xF6B90B9A3B4F8493u64;
    /// `vicehook-0.27.0/inc/natives.h:4800` — full hash `0xE14D40F7F7B2B95D` —
    /// `VI_GET_PERSCHAR_CHARACTER_HASH(Entity) -> int` (Heavy Weight `whoOf`, `heavy_weight.cpp:771-784`)
    N_VI_GET_PERSCHAR_CHARACTER_HASH = 0xE14D40F7F7B2B95Du64;
    /// `companion/cp_natives.h:319` — full hash `0x153112DE9E89808C`
    N_WAS_PED_KNOCKED_OUT = 0x153112DE9E89808Cu64;
    /// `open_access.cpp:81` — full hash `0x1DCC2C16FEAFF6BF`
    N_WEAPONS_DISABLED = 0x1DCC2C16FEAFF6BFu64;
    /// `companion/cp_natives.h:43` — full hash `0x879D40B162C2AFA6`
    N__CLEAR_PED_COMBAT_GROUP = 0x879D40B162C2AFA6u64;
}
