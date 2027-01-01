//! Companion Pets breed catalogue (`cp_breeds.h` / `breeds.cpp`).

use std::sync::{Mutex, OnceLock};

/// `cp::Species`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Species {
    Dog,
    Cat,
    Alligator,
    /// Wild land animals (bears, big cats, boars, ...); recruited by subduing and taming
 /// instead of a single hold .
    Wildlife,
}

/// Every species in menu / validity-table order.
pub const ALL_SPECIES: [Species; 4] = [Species::Dog, Species::Cat, Species::Alligator, Species::Wildlife];

/// `cp::PetSize`: Small = tighter carry offset; Large = scaled out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PetSize {
    Small,
    #[default]
    Large,
}

/// `cp::Breed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Breed {
    pub id: &'static str,
    pub species: Species,
    pub hash64: u64,
    pub label_en: &'static str,
    pub label_tr: &'static str,
    pub size: PetSize,
}

const DOGS: &[Breed] = &[
    Breed { id: "crm_dog_boxer_f_00", species: Species::Dog, hash64: 0x696A_D784_7185_03C1, label_en: "Boxer", label_tr: "Boxer", size: PetSize::Large },
    Breed { id: "crm_dog_boxer_m_00", species: Species::Dog, hash64: 0xDD85_8E36_C437_48F1, label_en: "Boxer", label_tr: "Boxer", size: PetSize::Large },
    Breed { id: "crm_dog_boxerstray_m_00", species: Species::Dog, hash64: 0x9957_5132_1914_7E9C, label_en: "Boxer (stray)", label_tr: "Sokak Boxer", size: PetSize::Large },
    Breed { id: "crm_dog_bulldogfrench_f_00", species: Species::Dog, hash64: 0x524F_727E_17D9_E3DA, label_en: "French Bulldog", label_tr: "Fransız Bulldog", size: PetSize::Large },
    Breed { id: "crm_dog_bulldogfrench_m_00", species: Species::Dog, hash64: 0xC968_E544_7A26_CB76, label_en: "French Bulldog", label_tr: "Fransız Bulldog", size: PetSize::Large },
    Breed { id: "crm_dog_bulldogfrenchstray_m_00", species: Species::Dog, hash64: 0xBF09_68D0_E726_B44C, label_en: "French Bulldog (stray)", label_tr: "Sokak Fransız Bulldog", size: PetSize::Large },
    Breed { id: "crm_dog_carolina_m_00", species: Species::Dog, hash64: 0xED44_18E4_994E_2A59, label_en: "Carolina Dog", label_tr: "Carolina Köpeği", size: PetSize::Large },
    Breed { id: "crm_dog_carolinastray_f_00", species: Species::Dog, hash64: 0xF32D_8887_26E0_B25E, label_en: "Carolina Dog (stray)", label_tr: "Sokak Carolina", size: PetSize::Large },
    Breed { id: "crm_dog_carolinastray_m_00", species: Species::Dog, hash64: 0x567E_5686_EE64_E605, label_en: "Carolina Dog (stray)", label_tr: "Sokak Carolina", size: PetSize::Large },
    Breed { id: "crm_dog_catahoulacur_f_00", species: Species::Dog, hash64: 0x69B3_CE59_5C36_A94F, label_en: "Catahoula Cur", label_tr: "Catahoula Cur", size: PetSize::Large },
    Breed { id: "crm_dog_catahoulacur_m_00", species: Species::Dog, hash64: 0x757D_29DD_008C_9A10, label_en: "Catahoula Cur", label_tr: "Catahoula Cur", size: PetSize::Large },
    Breed { id: "crm_dog_catahoulacurstray_m_00", species: Species::Dog, hash64: 0xA907_2816_5725_A86D, label_en: "Catahoula Cur (stray)", label_tr: "Sokak Catahoula", size: PetSize::Large },
    Breed { id: "crm_dog_chihuahua_f_00", species: Species::Dog, hash64: 0x1FC1_05F7_12AC_5FFE, label_en: "Chihuahua", label_tr: "Chihuahua", size: PetSize::Small },
    Breed { id: "crm_dog_chihuahua_m_00", species: Species::Dog, hash64: 0x4CEF_56F7_4A60_D46A, label_en: "Chihuahua", label_tr: "Chihuahua", size: PetSize::Small },
    Breed { id: "crm_dog_chihuahuastray_m_00", species: Species::Dog, hash64: 0xD0D9_D90B_4952_D157, label_en: "Chihuahua (stray)", label_tr: "Sokak Chihuahua", size: PetSize::Small },
    Breed { id: "crm_dog_collieborder_f_00", species: Species::Dog, hash64: 0x4FE7_CCDE_F490_A242, label_en: "Border Collie", label_tr: "Border Collie", size: PetSize::Large },
    Breed { id: "crm_dog_collieborder_m_00", species: Species::Dog, hash64: 0xDBBA_7C3D_07B7_6953, label_en: "Border Collie", label_tr: "Border Collie", size: PetSize::Large },
    Breed { id: "crm_dog_collieborderstray_m_00", species: Species::Dog, hash64: 0x3F6A_C9CC_0528_4F83, label_en: "Border Collie (stray)", label_tr: "Sokak Border Collie", size: PetSize::Large },
    Breed { id: "crm_dog_foxhoundamerican_f_00", species: Species::Dog, hash64: 0x5301_19CE_2C8C_2C7B, label_en: "American Foxhound", label_tr: "Amerikan Foxhound", size: PetSize::Large },
    Breed { id: "crm_dog_foxhoundamerican_m_00", species: Species::Dog, hash64: 0xF214_BEDD_CCA5_D317, label_en: "American Foxhound", label_tr: "Amerikan Foxhound", size: PetSize::Large },
    Breed { id: "crm_dog_malinoisbelgian_f_00", species: Species::Dog, hash64: 0xF392_8FEB_8B3A_9E6A, label_en: "Belgian Malinois", label_tr: "Belçika Malinois", size: PetSize::Large },
    Breed { id: "crm_dog_malinoisbelgian_m_00", species: Species::Dog, hash64: 0x9358_E3A8_4ADD_3C63, label_en: "Belgian Malinois", label_tr: "Belçika Malinois", size: PetSize::Large },
    Breed { id: "crm_dog_maltese_f_00", species: Species::Dog, hash64: 0x28AA_5A0B_4023_564A, label_en: "Maltese", label_tr: "Maltese", size: PetSize::Small },
    Breed { id: "crm_dog_maltese_m_00", species: Species::Dog, hash64: 0xEB46_F305_5CFC_D3B6, label_en: "Maltese", label_tr: "Maltese", size: PetSize::Small },
    Breed { id: "crm_dog_pinscherdoberman_f_00", species: Species::Dog, hash64: 0x0D21_8D6D_1BC9_A48E, label_en: "Doberman Pinscher", label_tr: "Doberman", size: PetSize::Large },
    Breed { id: "crm_dog_pinscherdoberman_m_00", species: Species::Dog, hash64: 0x72FA_12A8_666E_FEF6, label_en: "Doberman Pinscher", label_tr: "Doberman", size: PetSize::Large },
    Breed { id: "crm_dog_poodlestandard_f_00", species: Species::Dog, hash64: 0xA09E_6949_41B7_6EC4, label_en: "Standard Poodle", label_tr: "Standart Poodle", size: PetSize::Large },
    Breed { id: "crm_dog_poodlestandard_m_00", species: Species::Dog, hash64: 0x86F5_82C8_46A9_860E, label_en: "Standard Poodle", label_tr: "Standart Poodle", size: PetSize::Large },
    Breed { id: "crm_dog_retrieverlabrador_m_00", species: Species::Dog, hash64: 0x9067_2F82_474E_460F, label_en: "Labrador Retriever", label_tr: "Labrador", size: PetSize::Large },
    Breed { id: "crm_dog_retrieverlabradorstray_f_00", species: Species::Dog, hash64: 0xAC85_42F2_AC43_8A96, label_en: "Labrador Retriever (stray)", label_tr: "Sokak Labrador", size: PetSize::Large },
    Breed { id: "crm_dog_retrieverlabradorstray_m_00", species: Species::Dog, hash64: 0xC9B1_F359_8F91_1CB1, label_en: "Labrador Retriever (stray)", label_tr: "Sokak Labrador", size: PetSize::Large },
    Breed { id: "crm_dog_rottweiler_f_00", species: Species::Dog, hash64: 0x3B73_1846_4FD7_8059, label_en: "Rottweiler", label_tr: "Rottweiler", size: PetSize::Large },
    Breed { id: "crm_dog_rottweiler_m_00", species: Species::Dog, hash64: 0x3CD1_5BC7_AE86_F886, label_en: "Rottweiler", label_tr: "Rottweiler", size: PetSize::Large },
    Breed { id: "crm_dog_rottweilerstray_m_00", species: Species::Dog, hash64: 0xD067_B5F0_EDEA_FCCF, label_en: "Rottweiler (stray)", label_tr: "Sokak Rottweiler", size: PetSize::Large },
    Breed { id: "crm_dog_shepherdaustralian_m_00", species: Species::Dog, hash64: 0x7B17_DF6E_9F69_4C8F, label_en: "Australian Shepherd", label_tr: "Avustralya Çoban Köpeği", size: PetSize::Large },
    Breed { id: "crm_dog_shepherdgerman_f_00", species: Species::Dog, hash64: 0xCBA2_2053_E601_503A, label_en: "German Shepherd", label_tr: "Alman Kurdu", size: PetSize::Large },
    Breed { id: "crm_dog_shepherdgerman_m_00", species: Species::Dog, hash64: 0x1CFE_14F5_5D98_CE23, label_en: "German Shepherd", label_tr: "Alman Kurdu", size: PetSize::Large },
    Breed { id: "crm_dog_shepherdgermanstray_m_00", species: Species::Dog, hash64: 0xA404_2CEB_CB47_589E, label_en: "German Shepherd (stray)", label_tr: "Sokak Alman Kurdu", size: PetSize::Large },
    Breed { id: "crm_dog_terrierbullpitamerican_f_00", species: Species::Dog, hash64: 0x21C2_2A21_438D_2714, label_en: "American Pit Bull Terrier", label_tr: "Amerikan Pitbull", size: PetSize::Large },
    Breed { id: "crm_dog_terrierbullpitamerican_m_00", species: Species::Dog, hash64: 0x93E7_B257_92C9_42F7, label_en: "American Pit Bull Terrier", label_tr: "Amerikan Pitbull", size: PetSize::Large },
    Breed { id: "crm_dog_terrierbullpitamericanstray_m_00", species: Species::Dog, hash64: 0xE502_DFE9_7EC6_494E, label_en: "American Pit Bull Terrier (stray)", label_tr: "Sokak Pitbull", size: PetSize::Large },
    Breed { id: "crm_dog_terrieryorkshire_f_00", species: Species::Dog, hash64: 0x8948_195E_4814_E12E, label_en: "Yorkshire Terrier", label_tr: "Yorkshire Terrier", size: PetSize::Small },
    Breed { id: "crm_dog_terrieryorkshire_m_00", species: Species::Dog, hash64: 0xA4BC_4033_28D2_5299, label_en: "Yorkshire Terrier", label_tr: "Yorkshire Terrier", size: PetSize::Small },
];

const CATS: &[Breed] = &[
    Breed { id: "crm_cat_feral_m_00", species: Species::Cat, hash64: 0x9F0F_8BC9_AA74_74B5, label_en: "Feral Cat", label_tr: "Sokak Kedisi", size: PetSize::Small },
    Breed { id: "crm_cat_shorthairamerican_m_00", species: Species::Cat, hash64: 0xE691_75F2_00B5_51C1, label_en: "American Shorthair", label_tr: "Amerikan Shorthair", size: PetSize::Small },
    Breed { id: "crm_cat_domestic_m_00", species: Species::Cat, hash64: 0x4E96_EEC0_08E8_4A97, label_en: "Domestic Cat", label_tr: "Ev Kedisi", size: PetSize::Small },
];

const ALLIGATORS: &[Breed] = &[
    Breed { id: "a_c_alligator_01", species: Species::Alligator, hash64: 0xE164_99EB_1B7A_6734, label_en: "Alligator", label_tr: "Timsah", size: PetSize::Large },
    Breed { id: "crr_alligator_american_m_00", species: Species::Alligator, hash64: 0xD824_844D_21A1_8524, label_en: "American Alligator", label_tr: "Amerikan Timsahı", size: PetSize::Large },
    Breed { id: "crr_alligator_american_m_01", species: Species::Alligator, hash64: 0x2BAC_3FDB_15AB_81A9, label_en: "American Alligator", label_tr: "Amerikan Timsahı", size: PetSize::Large },
    Breed { id: "crr_alligator_american_m_02", species: Species::Alligator, hash64: 0xCC16_3C23_E5B4_C53A, label_en: "American Alligator", label_tr: "Amerikan Timsahı", size: PetSize::Large },
    Breed { id: "crr_alligator_legendary_m_00", species: Species::Alligator, hash64: 0x3B07_B997_653A_57C7, label_en: "Legendary Alligator", label_tr: "Efsanevi Timsah", size: PetSize::Large },
];

const WILDLIFE: &[Breed] = &[
    Breed { id: "crm_bear_blackamerican_m_00", species: Species::Wildlife, hash64: 0x77DC_3510_037D_CE9B, label_en: "American Black Bear", label_tr: "Amerikan Kara Ayısı", size: PetSize::Large },
    Breed { id: "crm_bear_legendary_m_00", species: Species::Wildlife, hash64: 0x0A96_439A_0064_36D6, label_en: "Legendary Bear", label_tr: "Efsanevi Ayı", size: PetSize::Large },
    Breed { id: "crm_bear_polar_f_00", species: Species::Wildlife, hash64: 0x2FFE_1F58_C74E_6F91, label_en: "Polar Bear (Female)", label_tr: "Kutup Ayısı (Dişi)", size: PetSize::Large },
    Breed { id: "crm_bear_polar_m_00", species: Species::Wildlife, hash64: 0xA10C_2CC4_0A89_9475, label_en: "Polar Bear (Male)", label_tr: "Kutup Ayısı (Erkek)", size: PetSize::Large },
    Breed { id: "crm_tiger_bengal_m_00", species: Species::Wildlife, hash64: 0xE7F7_F58D_C546_86D9, label_en: "Bengal Tiger", label_tr: "Bengal Kaplanı", size: PetSize::Large },
    Breed { id: "crm_panther_black_m_00", species: Species::Wildlife, hash64: 0xC6E7_E492_66B1_EE9F, label_en: "Black Panther", label_tr: "Kara Panter", size: PetSize::Large },
    Breed { id: "crm_panther_florida_f_00", species: Species::Wildlife, hash64: 0x0360_9D1A_43FB_5AA9, label_en: "Florida Panther (Female)", label_tr: "Florida Panteri (Dişi)", size: PetSize::Large },
    Breed { id: "crm_panther_florida_m_00", species: Species::Wildlife, hash64: 0x2641_7F50_D074_6FE7, label_en: "Florida Panther (Male)", label_tr: "Florida Panteri (Erkek)", size: PetSize::Large },
    Breed { id: "crm_panther_legendary_m_00", species: Species::Wildlife, hash64: 0xE33C_86AE_4646_CB4E, label_en: "Legendary Panther", label_tr: "Efsanevi Panter", size: PetSize::Large },
    Breed { id: "crm_panther_rareblacksouthern_m_00", species: Species::Wildlife, hash64: 0x492F_E289_9573_7A67, label_en: "Rare Southern Black Panther", label_tr: "Nadir Güney Kara Panteri", size: PetSize::Large },
    Breed { id: "crm_boar_legendary_m_00", species: Species::Wildlife, hash64: 0x7A83_8884_E2AD_865C, label_en: "Legendary Boar", label_tr: "Efsanevi Yaban Domuzu", size: PetSize::Large },
    Breed { id: "crm_boar_rarespotted_m_00", species: Species::Wildlife, hash64: 0x2110_B545_23C9_864C, label_en: "Rare Spotted Boar", label_tr: "Nadir Benekli Yaban Domuzu", size: PetSize::Large },
    Breed { id: "crm_boar_wild_m_00", species: Species::Wildlife, hash64: 0x63CD_79FA_8E9A_2350, label_en: "Wild Boar", label_tr: "Yaban Domuzu", size: PetSize::Large },
    Breed { id: "crm_boar_wild_m_01", species: Species::Wildlife, hash64: 0xD6E4_129A_62C0_9770, label_en: "Wild Boar", label_tr: "Yaban Domuzu", size: PetSize::Large },
    Breed { id: "crm_bobcat_florida_m_00", species: Species::Wildlife, hash64: 0xFC68_E808_B510_F820, label_en: "Florida Bobcat", label_tr: "Florida Vaşak Kedisi", size: PetSize::Small },
    Breed { id: "crm_bobcat_rareblack_m_00", species: Species::Wildlife, hash64: 0x7921_A5A9_62E0_157A, label_en: "Rare Black Bobcat", label_tr: "Nadir Kara Vaşak Kedisi", size: PetSize::Small },
    Breed { id: "crm_coyote_m_00", species: Species::Wildlife, hash64: 0xDF44_DF51_98CA_F527, label_en: "Coyote", label_tr: "Kır Kurdu", size: PetSize::Small },
    Breed { id: "crm_coyote_legendary_m_00", species: Species::Wildlife, hash64: 0x5BDB_951F_D578_A409, label_en: "Legendary Coyote", label_tr: "Efsanevi Kır Kurdu", size: PetSize::Small },
    Breed { id: "crm_fox_gray_m_00", species: Species::Wildlife, hash64: 0x5409_96C4_036D_DA07, label_en: "Gray Fox", label_tr: "Gri Tilki", size: PetSize::Small },
    Breed { id: "crm_fox_legendary_m_00", species: Species::Wildlife, hash64: 0x45B2_15F3_E2E3_7C29, label_en: "Legendary Fox", label_tr: "Efsanevi Tilki", size: PetSize::Small },
    Breed { id: "crm_fox_rareblack_m_00", species: Species::Wildlife, hash64: 0xC225_F547_AA7B_B0CB, label_en: "Rare Black Fox", label_tr: "Nadir Kara Tilki", size: PetSize::Small },
    Breed { id: "crm_fox_raregolden_m_00", species: Species::Wildlife, hash64: 0x4E7D_BE50_742D_C605, label_en: "Rare Golden Fox", label_tr: "Nadir Altın Tilki", size: PetSize::Small },
    Breed { id: "crm_fox_redamerican_m_00", species: Species::Wildlife, hash64: 0x124B_F883_A1E4_81BB, label_en: "American Red Fox", label_tr: "Amerikan Kızıl Tilkisi", size: PetSize::Small },
    Breed { id: "crm_deer_whitetailed_f_00", species: Species::Wildlife, hash64: 0x46D0_6C3A_FD22_99E8, label_en: "White-Tailed Deer (Female)", label_tr: "Beyaz Kuyruklu Geyik (Dişi)", size: PetSize::Large },
    Breed { id: "crm_deer_whitetailed_m_00", species: Species::Wildlife, hash64: 0x7527_005B_005C_813E, label_en: "White-Tailed Deer (Male)", label_tr: "Beyaz Kuyruklu Geyik (Erkek)", size: PetSize::Large },
    Breed { id: "crm_deer_legendary_m_00", species: Species::Wildlife, hash64: 0x37DC_BB43_93B3_4BD3, label_en: "Legendary Deer", label_tr: "Efsanevi Geyik", size: PetSize::Large },
    Breed { id: "crm_deer_agh_f_00", species: Species::Wildlife, hash64: 0x0579_8511_01E0_49D1, label_en: "Deer (AGH) (Female)", label_tr: "Geyik (AGH) (Dişi)", size: PetSize::Large },
    Breed { id: "crm_deer_agh_m_00", species: Species::Wildlife, hash64: 0xF66D_7863_83A5_64C6, label_en: "Deer (AGH) (Male)", label_tr: "Geyik (AGH) (Erkek)", size: PetSize::Large },
    Breed { id: "crm_deer_aghlegendary_m_00", species: Species::Wildlife, hash64: 0x75A0_5266_990C_8F4B, label_en: "Legendary Deer (AGH)", label_tr: "Efsanevi Geyik (AGH)", size: PetSize::Large },
    Breed { id: "crm_deer_rarepileated_m_00", species: Species::Wildlife, hash64: 0x7F18_A6F2_47C3_BD14, label_en: "Rare Pileated Deer", label_tr: "Nadir Tepeli Geyik", size: PetSize::Large },
    Breed { id: "crm_chimpanzee_m_00", species: Species::Wildlife, hash64: 0x0EC4_3010_C3A2_7EED, label_en: "Chimpanzee", label_tr: "Şempanze", size: PetSize::Large },
    Breed { id: "crm_chimpanzee_western_m_00", species: Species::Wildlife, hash64: 0x8134_9666_9306_689D, label_en: "Western Chimpanzee", label_tr: "Batı Şempanzesi", size: PetSize::Large },
    Breed { id: "crm_chimpanzee_western_m_01", species: Species::Wildlife, hash64: 0xE8F0_840C_0C34_1E94, label_en: "Western Chimpanzee", label_tr: "Batı Şempanzesi", size: PetSize::Large },
    Breed { id: "crm_chimpanzee_western_m_02", species: Species::Wildlife, hash64: 0x9F7E_E14A_86CE_7875, label_en: "Western Chimpanzee", label_tr: "Batı Şempanzesi", size: PetSize::Large },
    Breed { id: "crm_macaque_rhesus_m_00", species: Species::Wildlife, hash64: 0x2B36_F921_3FE7_74F5, label_en: "Rhesus Macaque", label_tr: "Hint Şebeği", size: PetSize::Small },
    Breed { id: "crm_monkey_capuchinwhiteheaded_m_00", species: Species::Wildlife, hash64: 0xC24C_B529_9FDF_7046, label_en: "White-Headed Capuchin", label_tr: "Ak Başlı Kapuçin", size: PetSize::Small },
    Breed { id: "crm_raccoon_northern_f_00", species: Species::Wildlife, hash64: 0xE63E_E319_C8A9_EFB1, label_en: "Northern Raccoon (Female)", label_tr: "Kuzey Rakunu (Dişi)", size: PetSize::Small },
    Breed { id: "crm_raccoon_northern_m_00", species: Species::Wildlife, hash64: 0xFB70_E5F4_1A8E_B361, label_en: "Northern Raccoon (Male)", label_tr: "Kuzey Rakunu (Erkek)", size: PetSize::Small },
    Breed { id: "crm_opossum_virginia_f_00", species: Species::Wildlife, hash64: 0x0C5D_1D77_DB4D_674B, label_en: "Virginia Opossum (Female)", label_tr: "Virginia Opossum (Dişi)", size: PetSize::Small },
    Breed { id: "crm_opossum_virginia_m_00", species: Species::Wildlife, hash64: 0x8C68_5EA7_5A1C_78D2, label_en: "Virginia Opossum (Male)", label_tr: "Virginia Opossum (Erkek)", size: PetSize::Small },
    Breed { id: "crm_skunk_spottedeastern_m_00", species: Species::Wildlife, hash64: 0xD489_5EB9_3B0B_210D, label_en: "Eastern Spotted Skunk", label_tr: "Doğu Benekli Kokarca", size: PetSize::Small },
];

const ZH_LABELS: &[(&str, &str)] = &[
    ("Boxer", "拳师犬"),
    ("Boxer (stray)", "拳师犬（流浪）"),
    ("French Bulldog", "法国斗牛犬"),
    ("French Bulldog (stray)", "法国斗牛犬（流浪）"),
    ("Carolina Dog", "卡罗莱纳犬"),
    ("Carolina Dog (stray)", "卡罗莱纳犬（流浪）"),
    ("Catahoula Cur", "卡塔胡拉猎犬"),
    ("Catahoula Cur (stray)", "卡塔胡拉猎犬（流浪）"),
    ("Chihuahua", "吉娃娃"),
    ("Chihuahua (stray)", "吉娃娃（流浪）"),
    ("Border Collie", "边境牧羊犬"),
    ("Border Collie (stray)", "边境牧羊犬（流浪）"),
    ("American Foxhound", "美国猎狐犬"),
    ("Belgian Malinois", "比利时马林诺斯犬"),
    ("Maltese", "马尔济斯犬"),
    ("Doberman Pinscher", "杜宾犬"),
    ("Standard Poodle", "标准贵宾犬"),
    ("Labrador Retriever", "拉布拉多寻回犬"),
    ("Labrador Retriever (stray)", "拉布拉多寻回犬（流浪）"),
    ("Rottweiler", "罗威纳犬"),
    ("Rottweiler (stray)", "罗威纳犬（流浪）"),
    ("Australian Shepherd", "澳大利亚牧羊犬"),
    ("German Shepherd", "德国牧羊犬"),
    ("German Shepherd (stray)", "德国牧羊犬（流浪）"),
    ("American Pit Bull Terrier", "美国比特斗牛梗"),
    ("American Pit Bull Terrier (stray)", "美国比特斗牛梗（流浪）"),
    ("Yorkshire Terrier", "约克夏梗"),
    ("Feral Cat", "野猫"),
    ("American Shorthair", "美国短毛猫"),
    ("Domestic Cat", "家猫"),
    ("Alligator", "短吻鳄"),
    ("American Alligator", "美洲短吻鳄"),
    ("Legendary Alligator", "传奇短吻鳄"),
    ("American Black Bear", "美洲黑熊"),
    ("Legendary Bear", "传奇熊"),
    ("Polar Bear (Female)", "北极熊（雌性）"),
    ("Polar Bear (Male)", "北极熊（雄性）"),
    ("Bengal Tiger", "孟加拉虎"),
    ("Black Panther", "黑豹"),
    ("Florida Panther (Female)", "佛罗里达美洲狮（雌性）"),
    ("Florida Panther (Male)", "佛罗里达美洲狮（雄性）"),
    ("Legendary Panther", "传奇美洲狮"),
    ("Rare Southern Black Panther", "稀有南部黑豹"),
    ("Legendary Boar", "传奇野猪"),
    ("Rare Spotted Boar", "稀有斑点野猪"),
    ("Wild Boar", "野猪"),
    ("Florida Bobcat", "佛罗里达山猫"),
    ("Rare Black Bobcat", "稀有黑化山猫"),
    ("Coyote", "郊狼"),
    ("Legendary Coyote", "传奇郊狼"),
    ("Gray Fox", "灰狐"),
    ("Legendary Fox", "传奇狐"),
    ("Rare Black Fox", "稀有黑狐"),
    ("Rare Golden Fox", "稀有金狐"),
    ("American Red Fox", "美洲赤狐"),
    ("White-Tailed Deer (Female)", "白尾鹿（雌性）"),
    ("White-Tailed Deer (Male)", "白尾鹿（雄性）"),
    ("Legendary Deer", "传奇鹿"),
    ("Deer (AGH) (Female)", "鹿（AGH）（雌性）"),
    ("Deer (AGH) (Male)", "鹿（AGH）（雄性）"),
    ("Legendary Deer (AGH)", "传奇鹿（AGH）"),
    ("Rare Pileated Deer", "稀有斑纹鹿"),
    ("Chimpanzee", "黑猩猩"),
    ("Western Chimpanzee", "西非黑猩猩"),
    ("Rhesus Macaque", "恒河猴"),
    ("White-Headed Capuchin", "白头卷尾猴"),
    ("Northern Raccoon (Female)", "北美浣熊（雌性）"),
    ("Northern Raccoon (Male)", "北美浣熊（雄性）"),
    ("Virginia Opossum (Female)", "弗吉尼亚负鼠（雌性）"),
    ("Virginia Opossum (Male)", "弗吉尼亚负鼠（雄性）"),
    ("Eastern Spotted Skunk", "东部斑臭鼬"),
];

/// `cp::breeds_dogs`.
pub fn breeds_dogs() -> &'static [Breed] {
    DOGS
}

/// `cp::breeds_cats`.
pub fn breeds_cats() -> &'static [Breed] {
    CATS
}

/// `cp::breeds_alligators`.
pub fn breeds_alligators() -> &'static [Breed] {
    ALLIGATORS
}

/// Wild land animals .
pub fn breeds_wildlife() -> &'static [Breed] {
    WILDLIFE
}

/// `cp::breeds_for`.
pub fn breeds_for(sp: Species) -> &'static [Breed] {
    match sp {
        Species::Cat => breeds_cats(),
        Species::Alligator => breeds_alligators(),
        Species::Wildlife => breeds_wildlife(),
        Species::Dog => breeds_dogs(),
    }
}

/// `cp::species_key`: "dog" / "cat" / "alligator" / "wildlife".
pub fn species_key(sp: Species) -> &'static str {
    match sp {
        Species::Cat => "cat",
        Species::Alligator => "alligator",
        Species::Wildlife => "wildlife",
        Species::Dog => "dog",
    }
}

/// Parses a saved species key; `None` for an unknown string.
pub fn species_from_key(key: &str) -> Option<Species> {
    ALL_SPECIES.into_iter().find(|&sp| species_key(sp) == key)
}

fn all_breeds() -> impl Iterator<Item = &'static Breed> {
    ALL_SPECIES.into_iter().flat_map(breeds_for)
}

/// `cp::breed_find`: dogs first, then cats, alligators, wildlife.
pub fn breed_find(id: &str) -> Option<&'static Breed> {
    all_breeds().find(|b| b.id == id)
}

/// Finds the breed whose model hash is `model`: dogs first, then cats, alligators, wildlife.
/// Hash 0 never matches (vehicles, props and missing models read as 0).
pub fn breed_find_by_hash(model: u64) -> Option<&'static Breed> {
    if model == 0 {
        return None;
    }
    all_breeds().find(|b| b.hash64 == model)
}

/// `cp::breed_default_dog` (`breeds_dogs()[36]`).
pub fn breed_default_dog() -> &'static Breed {
    &breeds_dogs()[36]
}

/// `cp::breed_default_cat` (`breeds_cats()[1]`).
pub fn breed_default_cat() -> &'static Breed {
    &breeds_cats()[1]
}

/// `cp::breed_default_alligator` (`breeds_alligators()[0]`).
pub fn breed_default_alligator() -> &'static Breed {
    &breeds_alligators()[0]
}

/// Default wildlife breed (`breeds_wildlife()[0]`, the American Black Bear).
pub fn breed_default_wildlife() -> &'static Breed {
    &breeds_wildlife()[0]
}

/// `cp::breed_label`: Turkish and Chinese labels, English otherwise.
pub fn breed_label(b: &Breed, lang: &str) -> &'static str {
    if lang == "tr" {
        return b.label_tr;
    }
    if lang == "zh" {
        for &(en, zh) in ZH_LABELS {
            if en == b.label_en {
                return zh;
            }
        }
    }
    b.label_en
}

struct Validity {
    dogs: Vec<bool>,
    cats: Vec<bool>,
    alligators: Vec<bool>,
    wildlife: Vec<bool>,
    ready: bool,
}

static VALIDITY: OnceLock<Mutex<Validity>> = OnceLock::new();

fn validity() -> std::sync::MutexGuard<'static, Validity> {
    VALIDITY
        .get_or_init(|| {
            Mutex::new(Validity {
                dogs: Vec::new(),
                cats: Vec::new(),
                alligators: Vec::new(),
                wildlife: Vec::new(),
                ready: false,
            })
        })
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn ok_list(v: &mut Validity, sp: Species) -> &mut Vec<bool> {
    match sp {
        Species::Cat => &mut v.cats,
        Species::Alligator => &mut v.alligators,
        Species::Wildlife => &mut v.wildlife,
        Species::Dog => &mut v.dogs,
    }
}

fn ok_slice(v: &Validity, sp: Species) -> &[bool] {
    match sp {
        Species::Cat => &v.cats,
        Species::Alligator => &v.alligators,
        Species::Wildlife => &v.wildlife,
        Species::Dog => &v.dogs,
    }
}

/// `cp::breeds_refresh_validity` without the native probe: the host supplies the per-breed
/// availability (`IS_MODEL_VALID || IS_MODEL_IN_CDIMAGE`) and the catalogue hides the rest.
pub fn breeds_refresh_validity<F: Fn(&Breed) -> bool>(is_available: F) {
    let mut v = validity();
    for sp in ALL_SPECIES {
        let flags: Vec<bool> = breeds_for(sp).iter().map(&is_available).collect();
        *ok_list(&mut v, sp) = flags;
    }
    v.ready = true;
}

/// Clears the runtime availability table (all breeds visible again).
pub fn breeds_clear_validity() {
    let mut v = validity();
    v.dogs.clear();
    v.cats.clear();
    v.alligators.clear();
    v.wildlife.clear();
    v.ready = false;
}

/// `cp::breed_model_available`.
pub fn breed_model_available(b: &Breed) -> bool {
    let list = breeds_for(b.species);
    let Some(i) = list.iter().position(|x| x.id == b.id) else {
        return false;
    };
    let v = validity();
    if !v.ready {
        return true;
    }
    ok_slice(&v, b.species).get(i).copied().unwrap_or(true)
}

/// `cp::breeds_count_available`.
pub fn breeds_count_available(sp: Species) -> usize {
    let list = breeds_for(sp);
    let v = validity();
    if !v.ready {
        return list.len();
    }
    let ok = ok_slice(&v, sp);
    (0..list.len().min(ok.len())).filter(|&i| ok[i]).count()
}

/// `cp::breed_next_available`: advances `idx` to the next available breed in `dir` (0 = stay on
/// `idx` when available, else the next one; >0 forward; <0 backward).
pub fn breed_next_available(sp: Species, idx: &mut usize, dir: i32) -> bool {
    let list = breeds_for(sp);
    let n = list.len();
    if n == 0 {
        return false;
    }
    let n_i = n as i32;
    let cur = (*idx % n) as i32;
    let step_dir = if dir == 0 {
        1
    } else if dir > 0 {
        1
    } else {
        -1
    };
    let start = if dir == 0 {
        cur
    } else {
        ((cur + step_dir) % n_i + n_i) % n_i
    };
    let v = validity();
    for k in 0..n_i {
        let i = ((start + k * step_dir) % n_i + n_i) % n_i;
        let ok = !v.ready || ok_slice(&v, sp).get(i as usize).copied().unwrap_or(true);
        if ok {
            *idx = i as usize;
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_in<'a>(list: &'a [Breed], id: &str) -> &'a Breed {
        list.iter().find(|b| b.id == id).unwrap_or_else(|| panic!("missing breed {id}"))
    }

    #[test]
    fn catalogue_sizes_and_species() {
        assert_eq!(breeds_dogs().len(), 43);
        assert_eq!(breeds_cats().len(), 3);
        assert_eq!(breeds_alligators().len(), 5);
        assert_eq!(breeds_wildlife().len(), 41);
        assert_eq!(breeds_for(Species::Dog).len(), 43);
        assert_eq!(breeds_for(Species::Cat).len(), 3);
        assert_eq!(breeds_for(Species::Alligator).len(), 5);
        assert_eq!(breeds_for(Species::Wildlife).len(), 41);
        for b in breeds_dogs() {
            assert_eq!(b.species, Species::Dog);
        }
        for b in breeds_cats() {
            assert_eq!(b.species, Species::Cat);
        }
        for b in breeds_alligators() {
            assert_eq!(b.species, Species::Alligator);
        }
        for b in breeds_wildlife() {
            assert_eq!(b.species, Species::Wildlife);
            assert_eq!(breed_find(b.id).map(|x| x.id), Some(b.id), "wildlife {} findable", b.id);
        }
        // Every breed id and model hash is unique across the whole catalogue.
        let mut ids: Vec<&str> = all_breeds().map(|b| b.id).collect();
        let total = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), total, "breed ids are unique");
        let mut hashes: Vec<u64> = all_breeds().map(|b| b.hash64).collect();
        hashes.sort_unstable();
        hashes.dedup();
        assert_eq!(hashes.len(), total, "model hashes are unique");
        assert_eq!(ALL_SPECIES.len(), 4);
    }

    #[test]
    fn defaults_and_lookup() {
        assert_eq!(breed_default_dog().id, "crm_dog_shepherdgerman_m_00");
        assert_eq!(breed_default_dog().hash64, 0x1CFE_14F5_5D98_CE23);
        assert_eq!(breed_default_cat().id, "crm_cat_shorthairamerican_m_00");
        assert_eq!(breed_default_alligator().id, "a_c_alligator_01");
        assert_eq!(breed_default_wildlife().id, "crm_bear_blackamerican_m_00");
        assert_eq!(breed_default_wildlife().hash64, 0x77DC_3510_037D_CE9B);

        assert_eq!(breed_find("crm_dog_chihuahua_f_00").unwrap().label_en, "Chihuahua");
        assert_eq!(breed_find("crm_cat_feral_m_00").unwrap().size, PetSize::Small);
        assert_eq!(breed_find("crr_alligator_legendary_m_00").unwrap().label_tr, "Efsanevi Timsah");
        assert!(breed_find("nope").is_none());

        assert_eq!(species_key(Species::Dog), "dog");
        assert_eq!(species_key(Species::Cat), "cat");
        assert_eq!(species_key(Species::Alligator), "alligator");
        assert_eq!(species_key(Species::Wildlife), "wildlife");
        for sp in ALL_SPECIES {
            assert_eq!(species_from_key(species_key(sp)), Some(sp));
        }
        assert_eq!(species_from_key("dragon"), None);
        assert_eq!(species_from_key(""), None);
    }

    #[test]
    fn sizes_and_labels() {
        let chi = find_in(breeds_dogs(), "crm_dog_chihuahua_f_00");
        assert_eq!(chi.size, PetSize::Small);
        let lab = find_in(breeds_dogs(), "crm_dog_retrieverlabrador_m_00");
        assert_eq!(lab.size, PetSize::Large);
        let cat = find_in(breeds_cats(), "crm_cat_domestic_m_00");
        assert_eq!(cat.size, PetSize::Small);

        assert_eq!(breed_label(lab, "tr"), "Labrador");
        assert_eq!(breed_label(lab, "zh"), "拉布拉多寻回犬");
        assert_eq!(breed_label(lab, "en"), "Labrador Retriever");
        assert_eq!(breed_label(lab, "fr"), "Labrador Retriever");
        let stray = find_in(breeds_dogs(), "crm_dog_boxerstray_m_00");
        assert_eq!(breed_label(stray, "zh"), "拳师犬（流浪）");
        let gator = find_in(breeds_alligators(), "crr_alligator_legendary_m_00");
        assert_eq!(breed_label(gator, "zh"), "传奇短吻鳄");
        assert_eq!(breed_label(gator, "tr"), "Efsanevi Timsah");
        let bear = find_in(breeds_wildlife(), "crm_bear_blackamerican_m_00");
        assert_eq!(bear.size, PetSize::Large);
        assert_eq!(breed_label(bear, "zh"), "美洲黑熊");
        assert_eq!(breed_label(bear, "tr"), "Amerikan Kara Ayısı");
        assert_eq!(breed_label(bear, "en"), "American Black Bear");
        let tiger = find_in(breeds_wildlife(), "crm_tiger_bengal_m_00");
        assert_eq!(breed_label(tiger, "zh"), "孟加拉虎");
        assert_eq!(tiger.size, PetSize::Large);
        let fox = find_in(breeds_wildlife(), "crm_fox_redamerican_m_00");
        assert_eq!(fox.size, PetSize::Small);
        for b in all_breeds() {
            assert_ne!(breed_label(b, "zh"), b.label_en, "no zh label for {}", b.id);
            assert!(!breed_label(b, "tr").is_empty(), "no tr label for {}", b.id);
        }
    }

    #[test]
    fn breed_find_by_hash_matches_models() {
        let lab = find_in(breeds_dogs(), "crm_dog_retrieverlabrador_m_00");
        assert_eq!(breed_find_by_hash(lab.hash64).map(|b| b.id), Some(lab.id));
        let cat = find_in(breeds_cats(), "crm_cat_domestic_m_00");
        assert_eq!(breed_find_by_hash(cat.hash64).map(|b| b.species), Some(Species::Cat));
        let gator = find_in(breeds_alligators(), "a_c_alligator_01");
        assert_eq!(breed_find_by_hash(gator.hash64).map(|b| b.id), Some(gator.id));
        // Wildlife models resolve to their breed and species.
        for id in [
            "crm_bear_blackamerican_m_00",
            "crm_bear_polar_m_00",
            "crm_tiger_bengal_m_00",
            "crm_panther_florida_m_00",
            "crm_boar_wild_m_00",
            "crm_deer_whitetailed_m_00",
            "crm_chimpanzee_m_00",
        ] {
            let b = find_in(breeds_wildlife(), id);
            assert_eq!(breed_find_by_hash(b.hash64).map(|x| x.id), Some(b.id));
            assert_eq!(breed_find_by_hash(b.hash64).map(|x| x.species), Some(Species::Wildlife));
        }
        assert_eq!(breed_find_by_hash(0x77DC_3510_037D_CE9B).map(|b| b.id), Some("crm_bear_blackamerican_m_00"));
        assert_eq!(breed_find_by_hash(0xE7F7_F58D_C546_86D9).map(|b| b.id), Some("crm_tiger_bengal_m_00"));
        assert!(breed_find_by_hash(0).is_none());
        assert!(breed_find_by_hash(0xDEAD_BEEF_0000_0001).is_none());
    }

    /// The validity table is a process-global cache; serialize the two tests that mutate it
    /// so parallel `cargo test` runs cannot interleave `breeds_clear_validity` / `refresh`.
    static VALIDITY_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn validity_hides_unavailable_breeds() {
        let _guard = VALIDITY_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        breeds_clear_validity();
        assert_eq!(breeds_count_available(Species::Cat), 3);
        assert!(breed_model_available(breed_default_cat()));
        let mut idx = 0usize;
        assert!(breed_next_available(Species::Cat, &mut idx, 0));
        assert_eq!(idx, 0);

        // Hide the middle cat and the first alligator.
        breeds_refresh_validity(|b| !matches!(b.id, "crm_cat_shorthairamerican_m_00" | "a_c_alligator_01"));
        assert_eq!(breeds_count_available(Species::Cat), 2);
        assert_eq!(breeds_count_available(Species::Alligator), 4);
        assert!(!breed_model_available(breed_default_cat()));
        assert!(breed_model_available(find_in(breeds_cats(), "crm_cat_feral_m_00")));

        let mut i = 0usize;
        assert!(breed_next_available(Species::Cat, &mut i, 1));
        assert_eq!(i, 2);
        assert!(breed_next_available(Species::Cat, &mut i, 1));
        assert_eq!(i, 0);
        assert!(breed_next_available(Species::Cat, &mut i, 0));
        assert_eq!(i, 0);
        assert!(breed_next_available(Species::Cat, &mut i, -1));
        assert_eq!(i, 2);

        let mut g = 4usize;
        assert!(breed_next_available(Species::Alligator, &mut g, 1));
        assert_eq!(g, 1);

        breeds_clear_validity();
        assert_eq!(breeds_count_available(Species::Dog), 43);
        assert_eq!(breeds_count_available(Species::Wildlife), 41);
    }

    #[test]
    fn validity_hides_unavailable_wildlife() {
        let _guard = VALIDITY_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        breeds_clear_validity();
        assert_eq!(breeds_count_available(Species::Wildlife), 41);
        assert!(breed_model_available(breed_default_wildlife()));

        // Only the black bear, the tiger and one deer exist on this build.
        breeds_refresh_validity(|b| {
            matches!(
                b.id,
                "crm_bear_blackamerican_m_00" | "crm_tiger_bengal_m_00" | "crm_deer_whitetailed_m_00"
            )
        });
        assert_eq!(breeds_count_available(Species::Wildlife), 3);
        assert!(breed_model_available(find_in(breeds_wildlife(), "crm_bear_blackamerican_m_00")));
        assert!(!breed_model_available(find_in(breeds_wildlife(), "crm_bear_polar_m_00")));
        assert_eq!(breeds_count_available(Species::Dog), 0);

        // Cycling from the default walks to the tiger, then the deer, then wraps.
        let mut i = 0usize;
        assert!(breed_next_available(Species::Wildlife, &mut i, 1));
        assert_eq!(breeds_wildlife()[i].id, "crm_tiger_bengal_m_00");
        assert!(breed_next_available(Species::Wildlife, &mut i, 1));
        assert_eq!(breeds_wildlife()[i].id, "crm_deer_whitetailed_m_00");
        assert!(breed_next_available(Species::Wildlife, &mut i, 1));
        assert_eq!(breeds_wildlife()[i].id, "crm_bear_blackamerican_m_00");

        breeds_clear_validity();
        assert_eq!(breeds_count_available(Species::Wildlife), 41);
    }
}
