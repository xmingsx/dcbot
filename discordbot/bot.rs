mod keep_alive;

mod state {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    use crate::db::Database;

    pub type Error = Box<dyn std::error::Error + Send + Sync>;
    pub type Context<'a> = poise::Context<'a, Data, Error>;

    pub struct Data {
        pub db: Database,
        pub http: reqwest::Client,
        pub gacha_cooldowns: Mutex<HashMap<u64, Instant>>,
        pub play_solo_cooldowns: Mutex<HashMap<u64, Instant>>,
    }

    impl Data {
        pub fn new(db: Database) -> Self {
            Self {
                db,
                http: reqwest::Client::new(),
                gacha_cooldowns: Mutex::new(HashMap::new()),
                play_solo_cooldowns: Mutex::new(HashMap::new()),
            }
        }
    }

    /// Checks if `user_id` is still on cooldown; if not, records the next expiration time
    /// and returns `None`. Otherwise returns the remaining seconds.
    pub fn check_and_set_cooldown(
        map: &Mutex<HashMap<u64, Instant>>,
        user_id: u64,
        duration: Duration,
    ) -> Option<f64> {
        let mut guard = map.lock().expect("cooldown mutex poisoned");
        let now = Instant::now();
        if let Some(&until) = guard.get(&user_id) {
            if until > now {
                return Some((until - now).as_secs_f64());
            }
        }
        guard.insert(user_id, now + duration);
        None
    }
}

mod db {
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgSslMode};
    use sqlx::{PgPool, Row};
    use std::str::FromStr;

    #[derive(Debug, Clone)]
    pub struct UserData {
        pub user_id: String,
        pub gems: i32,
        pub daily: String,
        pub solo_count: i32,
        pub clear_count: i32,
        pub fail_count: i32,
    }

    #[derive(Clone)]
    pub struct Database {
        pool: PgPool,
    }

    impl Database {
        /// Connects to PostgreSQL with `sslmode=require` and initializes required tables.
        pub async fn connect(database_url: &str) -> Result<Self, sqlx::Error> {
            let options = PgConnectOptions::from_str(database_url)?.ssl_mode(PgSslMode::Require);

            let pool = PgPoolOptions::new()
                .max_connections(10)
                .connect_with(options)
                .await?;

            let db = Self { pool };
            db.init_tables().await?;
            Ok(db)
        }

        async fn init_tables(&self) -> Result<(), sqlx::Error> {
            sqlx::query(
                r#"
                CREATE TABLE IF NOT EXISTS users (
                    user_id TEXT PRIMARY KEY,
                    gems INTEGER DEFAULT 0,
                    daily TEXT DEFAULT '',
                    solo_count INTEGER DEFAULT 0,
                    clear_count INTEGER DEFAULT 0,
                    fail_count INTEGER DEFAULT 0
                )
                "#,
            )
            .execute(&self.pool)
            .await?;

            sqlx::query(
                r#"
                CREATE TABLE IF NOT EXISTS cards (
                    id SERIAL PRIMARY KEY,
                    user_id TEXT NOT NULL,
                    card_id TEXT NOT NULL
                )
                "#,
            )
            .execute(&self.pool)
            .await?;

            Ok(())
        }

        /// Fetches an existing user or creates a default row if not found.
        pub async fn get_user(&self, user_id: u64) -> Result<UserData, sqlx::Error> {
            let uid = user_id.to_string();

            sqlx::query(
                r#"
                INSERT INTO users (user_id, gems, daily, solo_count, clear_count, fail_count)
                VALUES ($1, 0, '', 0, 0, 0)
                ON CONFLICT (user_id) DO NOTHING
                "#,
            )
            .bind(&uid)
            .execute(&self.pool)
            .await?;

            let row = sqlx::query(
                r#"
                SELECT user_id, gems, daily, solo_count, clear_count, fail_count
                FROM users
                WHERE user_id = $1
                "#,
            )
            .bind(&uid)
            .fetch_one(&self.pool)
            .await?;

            Ok(UserData {
                user_id: row.get("user_id"),
                gems: row.get::<Option<i32>, _>("gems").unwrap_or(0),
                daily: row.get::<Option<String>, _>("daily").unwrap_or_default(),
                solo_count: row.get::<Option<i32>, _>("solo_count").unwrap_or(0),
                clear_count: row.get::<Option<i32>, _>("clear_count").unwrap_or(0),
                fail_count: row.get::<Option<i32>, _>("fail_count").unwrap_or(0),
            })
        }

        pub async fn update_user(&self, user: &UserData) -> Result<(), sqlx::Error> {
            sqlx::query(
                r#"
                UPDATE users
                SET gems = $1,
                    daily = $2,
                    solo_count = $3,
                    clear_count = $4,
                    fail_count = $5
                WHERE user_id = $6
                "#,
            )
            .bind(user.gems)
            .bind(&user.daily)
            .bind(user.solo_count)
            .bind(user.clear_count)
            .bind(user.fail_count)
            .bind(&user.user_id)
            .execute(&self.pool)
            .await?;

            Ok(())
        }

        pub async fn add_card(&self, user_id: u64, card_id: &str) -> Result<(), sqlx::Error> {
            let uid = user_id.to_string();
            sqlx::query("INSERT INTO cards (user_id, card_id) VALUES ($1, $2)")
                .bind(&uid)
                .bind(card_id)
                .execute(&self.pool)
                .await?;

            Ok(())
        }

        pub async fn get_inventory(&self, user_id: u64) -> Result<Vec<String>, sqlx::Error> {
            let uid = user_id.to_string();
            let rows = sqlx::query("SELECT card_id FROM cards WHERE user_id = $1")
                .bind(&uid)
                .fetch_all(&self.pool)
                .await?;

            Ok(rows.into_iter().map(|r| r.get("card_id")).collect())
        }
    }
}

mod data {
    pub const MINORI_EMOJI: &str = "<:Minori_Hehehe:1509935548863742002>";
    pub const DEFAULT_EMBED_COLOR: u32 = 0xF0B85A;

    pub mod characters {
        #[derive(Debug, Clone, Copy)]
        pub struct Character {
            pub key: &'static str,
            pub name: &'static str,
            pub unit: &'static str,
            pub birthday: &'static str,
            pub quote: &'static str,
            pub color: u32,
            pub info: &'static str,
            pub images: &'static [&'static str],
            pub captions: &'static [&'static str],
        }
    
        pub const MINORI_MAIN_IMAGE: &str = "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Happy_Birthday%21%21_2025_%28Minori%29.png/revision/latest/scale-to-width-down/1000?cb=20250413150129";
    
        const MINORI_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Happy_Birthday%21%21_2025_%28Minori%29.png/revision/latest/scale-to-width-down/1000?cb=20250413150129",
            "https://static.wikia.nocookie.net/projectsekai/images/b/be/Glittering_Idol%21_T.png/revision/latest/scale-to-width-down/1000?cb=20250930030051",
            "https://static.wikia.nocookie.net/projectsekai/images/8/81/Each_Dream_Weaves_Another_T.png/revision/latest/scale-to-width-down/1000?cb=20240102194222",
            "https://static.wikia.nocookie.net/projectsekai/images/5/53/Blessings_From_My_Friends_T.png/revision/latest/scale-to-width-down/1000?cb=20211001233144",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2f/Happy_Birthday%21%21_2024_%28Minori%29.png/revision/latest/scale-to-width-down/1000?cb=20240413152651",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bf/Happy_Birthday%21%21_%28Minori%29.png/revision/latest/scale-to-width-down/1000?cb=20220413232810",
            "https://static.wikia.nocookie.net/projectsekai/images/2/20/All_I%27ve_Felt_T.png/revision/latest/scale-to-width-down/1000?cb=20240509060114",
            "https://static.wikia.nocookie.net/projectsekai/images/8/87/My_First_Vocal_Range_Check%21_T.png/revision/latest/scale-to-width-down/1000?cb=20220430031809",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4c/Watch_Me_Transform%21_T.png/revision/latest/scale-to-width-down/1000?cb=20240531050532",
            "https://static.wikia.nocookie.net/projectsekai/images/6/63/Falling_With_Honor_T.png/revision/latest/scale-to-width-down/1000?cb=20220630031857",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/I%27m_Gonna_Lose_My_Head%21_T.png/revision/latest/scale-to-width-down/1000?cb=20221031030101",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ed/The_Dreams_That_Get_Lost_In_The_Crowd_T.png/revision/latest/scale-to-width-down/1000?cb=20250808032731",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7d/Happy_Birthday%21%21_2023_%28Minori%29.png/revision/latest/scale-to-width-down/1000?cb=20230415090351",
            "https://static.wikia.nocookie.net/projectsekai/images/8/81/Dance_Of_Wishes_T.png/revision/latest/scale-to-width-down/1000?cb=20251231030116",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Watching_Her_Back_T.png/revision/latest/scale-to-width-down/1000?cb=20230930061929",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c0/Happy_Birthday%21%21_2026_%28Minori%29.png/revision/latest/scale-to-width-down/1000?cb=20260409150209",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/Fervor_Coaching%21%3F_T.png/revision/latest/scale-to-width-down/1000?cb=20260517030712",
        ];
    
        const MINORI_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2025",
            "✨ Glittering Idol!",
            "🌈 Each Dream Weaves Another",
            "🎁 Blessings From My Friends",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!!",
            "💖 All I've Felt",
            "🎤 My First Vocal Range Check!",
            "✨ Watch Me Transform!",
            "🎭 Falling With Honor",
            "😵 I'm Gonna Lose My Head!",
            "🌠 The Dreams That Get Lost In The Crowd",
            "🎂 Happy Birthday!! 2023",
            "💃 Dance Of Wishes",
            "👀 Watching Her Back",
            "🎂 Happy Birthday!! 2026",
            "🔥 Fervor Coaching!?",
        ];
    
        pub const CHARACTERS: &[Character] = &[
            // Virtual Singer
            Character {
                key: "miku",
                name: "🎤 Hatsune Miku",
                unit: "Virtual Singer",
                birthday: "31/08",
                quote: "Hãy cùng tạo nên âm nhạc nhé!",
                color: 0x39C5BB,
                info: "Ca sĩ ảo nổi tiếng nhất thế giới.\nXuất hiện trong nhiều SEKAI khác nhau.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/e/ea/Happy_Anniversary%21%21_2025_%28Miku%29.png/revision/latest/scale-to-width-down/1000?cb=20250830150323"],
                captions: &[],
            },
            Character {
                key: "luka",
                name: "💗 Megurine Luka",
                unit: "Virtual Singer",
                birthday: "30/01",
                quote: "Âm nhạc luôn kết nối mọi người.",
                color: 0xF6A4C9,
                info: "Virtual Singer trưởng thành và dịu dàng.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/e/ed/Happy_Anniversary%21%21_2025_%28Luka%29.png/revision/latest/scale-to-width-down/1000?cb=20250129150033"],
                captions: &[],
            },
            Character {
                key: "meiko",
                name: "🍷 MEIKO",
                unit: "Virtual Singer",
                birthday: "05/11",
                quote: "Hãy tự tin tiến về phía trước.",
                color: 0xD84B4B,
                info: "Virtual Singer đáng tin cậy.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/d/df/Happy_Anniversary%21%21_2024_%28MEIKO%29.png/revision/latest/scale-to-width-down/1000?cb=20241104150013"],
                captions: &[],
            },
            Character {
                key: "rin",
                name: "🍊 Kagamine Rin",
                unit: "Virtual Singer",
                birthday: "27/12",
                quote: "Cùng vui vẻ nào!",
                color: 0xFFD54F,
                info: "Một nửa của bộ đôi Kagamine.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/0/09/Happy_Anniversary%21%21_2024_%28Rin%29.png/revision/latest/scale-to-width-down/1000?cb=20241226150134"],
                captions: &[],
            },
            Character {
                key: "len",
                name: "🍌 Kagamine Len",
                unit: "Virtual Singer",
                birthday: "27/12",
                quote: "Mình sẽ cố gắng hết sức!",
                color: 0xF9E64F,
                info: "Một nửa của bộ đôi Kagamine.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/0/06/Happy_Anniversary%21%21_2024_%28Len%29.png/revision/latest/scale-to-width-down/1000?cb=20241226150151"],
                captions: &[],
            },
            Character {
                key: "kaito",
                name: "🧣 KAITO",
                unit: "Virtual Singer",
                birthday: "17/02",
                quote: "Đừng lo, mọi chuyện sẽ ổn thôi.",
                color: 0x4F7FFF,
                info: "Virtual Singer đáng tin cậy.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/4/4a/Happy_Anniversary%21%21_2025_%28KAITO%29.png/revision/latest/scale-to-width-down/1000?cb=20250216153336"],
                captions: &[],
            },
            // Leo/need
            Character {
                key: "ichika",
                name: "🎸 Ichika Hoshino",
                unit: "Leo/need",
                birthday: "11/08",
                quote: "Mình muốn truyền tải cảm xúc qua âm nhạc.",
                color: 0x33A1FF,
                info: "Guitarist và vocalist của Leo/need.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/2/2c/Happy_Birthday%21%21_2025_%28Ichika%29.png/revision/latest/scale-to-width-down/1000?cb=20250810150111"],
                captions: &[],
            },
            Character {
                key: "saki",
                name: "⭐ Saki Tenma",
                unit: "Leo/need",
                birthday: "09/05",
                quote: "Mỗi ngày đều thật tuyệt vời!",
                color: 0xFFE066,
                info: "Keyboardist của Leo/need.\nEm gái của Tsukasa Tenma.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/e/e8/Happy_Birthday%21%21_2025_%28Saki%29.png/revision/latest/scale-to-width-down/1000?cb=20250508150430"],
                captions: &[],
            },
            Character {
                key: "honami",
                name: "🥁 Honami Mochizuki",
                unit: "Leo/need",
                birthday: "27/10",
                quote: "Mình muốn giúp đỡ mọi người.",
                color: 0xF4B183,
                info: "Drummer của Leo/need.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/6/6f/Happy_Birthday%21%21_2024_%28Honami%29.png/revision/latest/scale-to-width-down/1000?cb=20241026150131"],
                captions: &[],
            },
            Character {
                key: "shiho",
                name: "🎸 Shiho Hinomori",
                unit: "Leo/need",
                birthday: "08/01",
                quote: "Âm nhạc là thứ mình yêu thích nhất.",
                color: 0x8BC34A,
                info: "Bassist của Leo/need.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/e/eb/Happy_Birthday%21%21_2025_%28Shiho%29.png/revision/latest/scale-to-width-down/1000?cb=20250107164523"],
                captions: &[],
            },
            // MORE MORE JUMP!
            Character {
                key: "minori",
                name: "🌼 Minori Hanasato",
                unit: "MORE MORE JUMP!",
                birthday: "14/04",
                quote: "Mình sẽ cố gắng hết sức!",
                color: 0xF8BBD0,
                info: "Học sinh năm hai tại Miyamasuzaka Girls Academy.\nThành viên MORE MORE JUMP!.\nLà một cô gái luôn cố gắng hết mình để theo đuổi ước mơ.",
                images: MINORI_IMAGES,
                captions: MINORI_CAPTIONS,
            },
            Character {
                key: "haruka",
                name: "🐧 Haruka Kiritani",
                unit: "MORE MORE JUMP!",
                birthday: "05/10",
                quote: "Mình sẽ tiếp tục tiến về phía trước.",
                color: 0x6EC6FF,
                info: "Học sinh năm hai tại Miyamasuzaka Girls Academy.\nThành viên MORE MORE JUMP!.\nTừng là một idol nổi tiếng trước khi gia nhập nhóm.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/d/dc/Happy_Birthday%21%21_2024_%28Haruka%29.png/revision/latest/scale-to-width-down/1000?cb=20241004150010"],
                captions: &[],
            },
            Character {
                key: "airi",
                name: "🍑 Airi Momoi",
                unit: "MORE MORE JUMP!",
                birthday: "19/03",
                quote: "Đừng đánh giá thấp thần tượng nhé!",
                color: 0xFF9EAA,
                info: "Học sinh năm ba tại Miyamasuzaka Girls Academy.\nThành viên MORE MORE JUMP!.\nLuôn năng động và mang lại bầu không khí vui vẻ.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/7/70/Happy_Birthday%21%21_2025_%28Airi%29.png/revision/latest/scale-to-width-down/1000?cb=20250318150009"],
                captions: &[],
            },
            Character {
                key: "shizuku",
                name: "💧 Shizuku Hinomori",
                unit: "MORE MORE JUMP!",
                birthday: "06/12",
                quote: "Mình muốn giúp đỡ mọi người.",
                color: 0x7CD4FF,
                info: "Học sinh năm ba tại Miyamasuzaka Girls Academy.\nThành viên MORE MORE JUMP!.\nNgười chị dịu dàng và luôn quan tâm đến mọi người.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/3/39/Happy_Birthday%21%21_2024_%28Shizuku%29.png/revision/latest/scale-to-width-down/1000?cb=20241205150501"],
                captions: &[],
            },
            // Vivid BAD SQUAD
            Character {
                key: "kohane",
                name: "🐹 Kohane Azusawa",
                unit: "Vivid BAD SQUAD",
                birthday: "02/03",
                quote: "Mình muốn hát cùng mọi người.",
                color: 0xFFB74D,
                info: "Thành viên Vivid BAD SQUAD.\nMột cô gái nhút nhát nhưng rất yêu âm nhạc.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/e/ef/Happy_Birthday%21%21_2025_%28Kohane%29.png/revision/latest/scale-to-width-down/1000?cb=20250301150608"],
                captions: &[],
            },
            Character {
                key: "an",
                name: "🎧 An Shiraishi",
                unit: "Vivid BAD SQUAD",
                birthday: "26/07",
                quote: "Hãy cho cả thế giới thấy âm nhạc của chúng ta!",
                color: 0x4FC3F7,
                info: "Thành viên Vivid BAD SQUAD.\nCon gái của chủ quán cà phê WEEKEND GARAGE.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/8/83/Happy_Birthday%21%21_2025_%28An%29.png/revision/latest/scale-to-width-down/1000?cb=20250725194454"],
                captions: &[],
            },
            Character {
                key: "akito",
                name: "🍊 Akito Shinonome",
                unit: "Vivid BAD SQUAD",
                birthday: "12/11",
                quote: "Tôi sẽ vượt qua bất kỳ giới hạn nào.",
                color: 0xFF8A65,
                info: "Thành viên Vivid BAD SQUAD.\nEm trai của Ena Shinonome.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/b/b7/Happy_Birthday%21%21_2024_%28Akito%29.png/revision/latest/scale-to-width-down/1000?cb=20241111150004"],
                captions: &[],
            },
            Character {
                key: "toya",
                name: "☕ Toya Aoyagi",
                unit: "Vivid BAD SQUAD",
                birthday: "25/05",
                quote: "Tôi muốn tự chọn con đường của mình.",
                color: 0x64B5F6,
                info: "Thành viên Vivid BAD SQUAD.\nTừng được đào tạo piano cổ điển.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/b/b4/Happy_Birthday%21%21_2025_%28Toya%29.png/revision/latest/scale-to-width-down/1000?cb=20250524150009"],
                captions: &[],
            },
            // Wonderlands x Showtime
            Character {
                key: "tsukasa",
                name: "🌟 Tsukasa Tenma",
                unit: "Wonderlands x Showtime",
                birthday: "17/05",
                quote: "Ta sẽ trở thành ngôi sao sáng nhất!",
                color: 0xFFD54F,
                info: "Trưởng nhóm Wonderlands x Showtime.\nAnh trai của Saki Tenma.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/5/5e/Happy_Birthday%21%21_2025_%28Tsukasa%29.png/revision/latest/scale-to-width-down/1000?cb=20250516150034"],
                captions: &[],
            },
            Character {
                key: "emu",
                name: "🍬 Emu Otori",
                unit: "Wonderlands x Showtime",
                birthday: "09/09",
                quote: "Wonderhoy~!",
                color: 0xFF80AB,
                info: "Thành viên Wonderlands x Showtime.\nLuôn tràn đầy năng lượng và niềm vui.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/3/32/Happy_Birthday%21%21_2025_%28Emu%29.png/revision/latest/scale-to-width-down/1000?cb=20250908165852"],
                captions: &[],
            },
            Character {
                key: "nene",
                name: "🎮 Nene Kusanagi",
                unit: "Wonderlands x Showtime",
                birthday: "20/07",
                quote: "Mình sẽ cố gắng hết sức.",
                color: 0x81C784,
                info: "Thành viên Wonderlands x Showtime.\nYêu thích game và hát rất hay.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/c/c6/Happy_Birthday%21%21_2025_%28Nene%29.png/revision/latest/scale-to-width-down/1000?cb=20250719150017"],
                captions: &[],
            },
            Character {
                key: "rui",
                name: "🎈 Rui Kamishiro",
                unit: "Wonderlands x Showtime",
                birthday: "24/06",
                quote: "Ý tưởng thú vị vừa xuất hiện rồi.",
                color: 0xBA68C8,
                info: "Đạo diễn sân khấu của Wonderlands x Showtime.\nThiên tài sáng tạo.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/e/eb/Happy_Birthday%21%21_2025_%28Rui%29.png/revision/latest/scale-to-width-down/1000?cb=20250623150053"],
                captions: &[],
            },
            // Nightcord at 25:00
            Character {
                key: "kanade",
                name: "🎼 Kanade Yoisaki",
                unit: "Nightcord at 25:00",
                birthday: "10/02",
                quote: "Mình muốn cứu ai đó bằng âm nhạc.",
                color: 0xB39DDB,
                info: "Người sáng tác nhạc của Nightcord at 25:00.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/4/4d/Happy_Birthday%21%21_2025_%28Kanade%29.png/revision/latest/scale-to-width-down/1000?cb=20250209154738"],
                captions: &[],
            },
            Character {
                key: "mafuyu",
                name: "❄️ Mafuyu Asahina",
                unit: "Nightcord at 25:00",
                birthday: "27/01",
                quote: "Mình thật sự là ai...?",
                color: 0x90CAF9,
                info: "Thành viên Nightcord at 25:00.\nMột học sinh ưu tú với nhiều áp lực.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/9/90/Happy_Birthday%21%21_2025_%28Mafuyu%29.png/revision/latest/scale-to-width-down/1000?cb=20250126150006"],
                captions: &[],
            },
            Character {
                key: "ena",
                name: "🎨 Ena Shinonome",
                unit: "Nightcord at 25:00",
                birthday: "30/04",
                quote: "Tôi muốn mọi người công nhận mình.",
                color: 0xF48FB1,
                info: "Thành viên Nightcord at 25:00.\nChị gái của Akito Shinonome.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/8/88/Happy_Birthday%21%21_2025_%28Ena%29.png/revision/latest/scale-to-width-down/1000?cb=20250429150013"],
                captions: &[],
            },
            Character {
                key: "mizuki",
                name: "🎀 Mizuki Akiyama",
                unit: "Nightcord at 25:00",
                birthday: "27/08",
                quote: "Hãy sống đúng với bản thân nhé.",
                color: 0xCE93D8,
                info: "Thành viên Nightcord at 25:00.\nChuyên thiết kế trang phục và phụ kiện.",
                images: &["https://static.wikia.nocookie.net/projectsekai/images/2/2d/Happy_Birthday%21%21_2025_%28Mizuki%29.png/revision/latest/scale-to-width-down/1000?cb=20250826153012"],
                captions: &[],
            },
        ];
    
        pub fn find_character(key: &str) -> Option<&'static Character> {
            let lower = key.to_lowercase();
            CHARACTERS.iter().find(|c| c.key == lower)
        }
    }

    pub mod cards {
        use rand::seq::SliceRandom;
    
        #[derive(Debug, Clone, Copy)]
        pub struct Card {
            pub id: &'static str,
            pub name: &'static str,
            pub character: &'static str,
            pub rarity: u8,
            pub image: &'static str,
        }
    
        pub const CARDS: &[Card] = &[
            Card {
                id: "minori_glittering_idol",
                name: "✨ Glittering Idol!",
                character: "Minori Hanasato",
                rarity: 4,
                image: "https://static.wikia.nocookie.net/projectsekai/images/b/be/Glittering_Idol%21_T.png/revision/latest/scale-to-width-down/1000?cb=20250930030051",
            },
            Card {
                id: "minori_each_dream",
                name: "🌈 Each Dream Weaves Another",
                character: "Minori Hanasato",
                rarity: 4,
                image: "https://static.wikia.nocookie.net/projectsekai/images/8/81/Each_Dream_Weaves_Another_T.png/revision/latest/scale-to-width-down/1000?cb=20240102194222",
            },
            Card {
                id: "minori_blessings",
                name: "🎁 Blessings From My Friends",
                character: "Minori Hanasato",
                rarity: 4,
                image: "https://static.wikia.nocookie.net/projectsekai/images/5/53/Blessings_From_My_Friends_T.png/revision/latest/scale-to-width-down/1000?cb=20211001233144",
            },
            Card {
                id: "minori_all_ive_felt",
                name: "💖 All I've Felt",
                character: "Minori Hanasato",
                rarity: 4,
                image: "https://static.wikia.nocookie.net/projectsekai/images/2/20/All_I%27ve_Felt_T.png/revision/latest/scale-to-width-down/1000?cb=20240509060114",
            },
            Card {
                id: "minori_vocal_range",
                name: "🎤 My First Vocal Range Check!",
                character: "Minori Hanasato",
                rarity: 4,
                image: "https://static.wikia.nocookie.net/projectsekai/images/8/87/My_First_Vocal_Range_Check%21_T.png/revision/latest/scale-to-width-down/1000?cb=20220430031809",
            },
            Card {
                id: "minori_transform",
                name: "✨ Watch Me Transform!",
                character: "Minori Hanasato",
                rarity: 4,
                image: "https://static.wikia.nocookie.net/projectsekai/images/4/4c/Watch_Me_Transform%21_T.png/revision/latest/scale-to-width-down/1000?cb=20240531050532",
            },
            Card {
                id: "minori_falling_honor",
                name: "🎭 Falling With Honor",
                character: "Minori Hanasato",
                rarity: 4,
                image: "https://static.wikia.nocookie.net/projectsekai/images/6/63/Falling_With_Honor_T.png/revision/latest/scale-to-width-down/1000?cb=20220630031857",
            },
            Card {
                id: "minori_lose_my_head",
                name: "😵 I'm Gonna Lose My Head!",
                character: "Minori Hanasato",
                rarity: 4,
                image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/I%27m_Gonna_Lose_My_Head%21_T.png/revision/latest/scale-to-width-down/1000?cb=20221031030101",
            },
            Card {
                id: "minori_dreams_lost",
                name: "🌠 The Dreams That Get Lost In The Crowd",
                character: "Minori Hanasato",
                rarity: 4,
                image: "https://static.wikia.nocookie.net/projectsekai/images/e/ed/The_Dreams_That_Get_Lost_In_The_Crowd_T.png/revision/latest/scale-to-width-down/1000?cb=20250808032731",
            },
            Card {
                id: "minori_dance_of_wishes",
                name: "💃 Dance Of Wishes",
                character: "Minori Hanasato",
                rarity: 4,
                image: "https://static.wikia.nocookie.net/projectsekai/images/8/81/Dance_Of_Wishes_T.png/revision/latest/scale-to-width-down/1000?cb=20251231030116",
            },
            Card {
                id: "minori_watching_her_back",
                name: "👀 Watching Her Back",
                character: "Minori Hanasato",
                rarity: 4,
                image: "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Watching_Her_Back_T.png/revision/latest/scale-to-width-down/1000?cb=20230930061929",
            },
            Card {
                id: "minori_fervor_coaching",
                name: "🔥 Fervor Coaching!?",
                character: "Minori Hanasato",
                rarity: 4,
                image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/Fervor_Coaching%21%3F_T.png/revision/latest/scale-to-width-down/1000?cb=20260517030712",
            },
        ];
    
        pub fn find_card(id: &str) -> Option<&'static Card> {
            CARDS.iter().find(|c| c.id == id)
        }
    
        pub fn roll_card() -> &'static Card {
            let mut rng = rand::thread_rng();
            CARDS.choose(&mut rng).expect("CARDS is non-empty")
        }
    }

    pub mod songs {
        #[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
        pub enum SongChoice {
            #[name = "Tell Your World"]
            TellYourWorld,
        }
    
        impl SongChoice {
            pub fn display_name(self) -> &'static str {
                match self {
                    Self::TellYourWorld => "Tell Your World",
                }
            }
    
            pub fn level(self, difficulty: DifficultyChoice) -> u32 {
                match self {
                    Self::TellYourWorld => match difficulty {
                        DifficultyChoice::Easy => 5,
                        DifficultyChoice::Normal => 10,
                        DifficultyChoice::Hard => 16,
                        DifficultyChoice::Expert => 22,
                        DifficultyChoice::Master => 26,
                        DifficultyChoice::Append => 25,
                    },
                }
            }
        }
    
        #[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
        pub enum DifficultyChoice {
            #[name = "Easy"]
            Easy,
            #[name = "Normal"]
            Normal,
            #[name = "Hard"]
            Hard,
            #[name = "Expert"]
            Expert,
            #[name = "Master"]
            Master,
            #[name = "Append"]
            Append,
        }
    
        impl DifficultyChoice {
            pub fn display_name(self) -> &'static str {
                match self {
                    Self::Easy => "Easy",
                    Self::Normal => "Normal",
                    Self::Hard => "Hard",
                    Self::Expert => "Expert",
                    Self::Master => "Master",
                    Self::Append => "Append",
                }
            }
    
            pub fn reward(self) -> i32 {
                match self {
                    Self::Easy => 10,
                    Self::Normal => 20,
                    Self::Hard => 30,
                    Self::Expert => 40,
                    Self::Master => 50,
                    Self::Append => 50,
                }
            }
        }
    
        #[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
        pub enum MusicChoice {
            #[name = "⭐ Hoshi ni Ichiban Chikai Basho (Leo/need)"]
            Hoshi,
        }
    
        impl MusicChoice {
            pub fn title(self) -> &'static str {
                match self {
                    Self::Hoshi => "⭐ Hoshi ni Ichiban Chikai Basho (Leo/need)",
                }
            }
    
            pub fn candidate_paths(self) -> &'static [&'static str] {
                match self {
                    Self::Hoshi => &[
                        "discordbot/Hoshi_ni_Ichiban_Chikai_Basho_(Full_Version_-_Leo-need).ogg",
                        "Hoshi_ni_Ichiban_Chikai_Basho_(Full_Version_-_Leo-need).ogg",
                    ],
                }
            }
        }
    }

    pub mod messages {
        pub const GREETINGS: &[&str] = &[
            "🌼 Xin chào! Hôm nay bạn thế nào?",
            "💖 Rất vui được gặp bạn!",
            "✨ Chúc bạn một ngày thật tuyệt vời!",
            "🌸 Chào bạn! Cùng cố gắng nhé!",
            "☀️ Chúc bạn buổi sáng tràn đầy năng lượng!",
            "🌙 Chúc bạn có một buổi tối thật thư giãn!",
            "🍀 Mong mọi điều tốt đẹp sẽ đến với bạn!",
            "🎶 Minori đến chào bạn đây!",
            "🌈 Hy vọng hôm nay bạn sẽ mỉm cười thật nhiều!",
            "⭐ Chúc bạn gặp nhiều may mắn!",
            "🎉 Chúc bạn có thật nhiều niềm vui!",
            "🌺 Cảm ơn vì đã ghé thăm mình!",
            "📚 Chúc bạn học tập thật tốt!",
            "💛 Chúc bạn làm việc hiệu quả nhé!",
            "🌷 Đừng quên nghỉ ngơi khi mệt nha!",
            "🎀 Minori luôn cổ vũ bạn!",
            "💫 Hãy tin vào bản thân mình nhé!",
            "🍑 Chúc bạn luôn hạnh phúc!",
            "🌻 Hôm nay chắc chắn sẽ là một ngày tốt đẹp!",
            "🩷 Chúc bạn thật nhiều tiếng cười!",
            "🌼 Mình rất vui vì được gặp bạn!",
            "☁️ Chúc bạn một ngày bình yên!",
            "🌠 Mong ước của bạn sẽ thành hiện thực!",
            "🎵 Hãy tận hưởng từng khoảnh khắc nhé!",
            "💝 Chúc bạn luôn gặp điều tích cực!",
            "🌟 Bạn đang làm rất tốt rồi!",
            "🍀 Đừng bỏ cuộc nhé!",
            "🌸 Cố lên, mình tin bạn làm được!",
            "🎈 Hôm nay hãy thật tự tin nha!",
            "🐣 Chúc bạn thật nhiều động lực!",
            "🌹 Chúc bạn luôn giữ được nụ cười!",
            "✨ Hãy bắt đầu ngày mới thật vui vẻ!",
            "💖 Chào mừng bạn quay trở lại!",
            "🌼 Mỗi ngày đều là một khởi đầu mới!",
            "🎉 Hãy tạo nên những kỷ niệm đẹp hôm nay!",
            "🌈 Mong bạn có một ngày đầy màu sắc!",
            "☕ Đừng quên uống nước nhé!",
            "🍰 Chúc bạn có thật nhiều niềm vui nho nhỏ!",
            "🎶 Cùng nhau cố gắng nào!",
            "💫 Chỉ cần tiến lên từng bước là được!",
            "🌷 Chúc bạn luôn gặp quý nhân giúp đỡ!",
            "🌸 Mình luôn ủng hộ bạn!",
            "⭐ Chúc mọi điều thuận lợi đến với bạn!",
            "💛 Hãy luôn yêu thương bản thân nhé!",
            "🌻 Chúc bạn tràn đầy cảm hứng!",
            "🍀 Hy vọng hôm nay thật suôn sẻ!",
            "🎀 Bạn thật tuyệt vời!",
            "🌠 Mỉm cười lên nào!",
            "🩷 Chúc bạn thật nhiều hạnh phúc!",
            "💖 Minori gửi bạn thật nhiều năng lượng tích cực!",
            "🌼 Chúc bạn một ngày không có muộn phiền!",
            "🎉 Hãy vui vẻ hết mình nhé!",
            "🌸 Chúc bạn gặp thật nhiều điều bất ngờ thú vị!",
            "⭐ Hôm nay chắc chắn sẽ ổn thôi!",
            "🌈 Chúc bạn luôn lạc quan!",
            "💛 Mọi nỗ lực của bạn đều đáng quý!",
            "🍀 Đừng quên tự thưởng cho mình nhé!",
            "🎶 Chúc bạn nghe được nhiều bài hát hay!",
            "☀️ Ánh nắng hôm nay dành cho bạn!",
            "🌙 Chúc bạn ngủ ngon nếu đã khuya!",
            "🌷 Cố gắng thêm một chút nữa nhé!",
            "💖 Bạn không hề đơn độc đâu!",
            "🌼 Chúc bạn luôn khỏe mạnh!",
            "🎀 Hãy giữ trái tim đầy hy vọng!",
            "⭐ Chúc bạn đạt được mục tiêu của mình!",
            "🍰 Mong hôm nay có thật nhiều điều ngọt ngào!",
            "🌸 Bạn làm tốt hơn mình nghĩ đấy!",
            "🌈 Mỗi ngày đều có điều đáng mong chờ!",
            "🎉 Hãy tận hưởng hiện tại nhé!",
            "💫 Đừng quên yêu chính mình!",
            "🌻 Chúc bạn luôn tràn đầy nhiệt huyết!",
            "🍀 Chúc bạn gặp nhiều điều may mắn bất ngờ!",
            "🩷 Mình luôn ở đây để cổ vũ bạn!",
            "🌷 Hôm nay hãy thử điều mới nhé!",
            "💖 Hy vọng bạn sẽ có thật nhiều niềm vui!",
            "🌼 Chúc bạn một ngày đầy tiếng cười!",
            "🎶 Hãy để âm nhạc tiếp thêm động lực!",
            "⭐ Chúc bạn thành công trong mọi việc!",
            "🌸 Bạn thật đáng ngưỡng mộ!",
            "☁️ Bình yên sẽ luôn ở bên bạn!",
            "💛 Chúc bạn luôn giữ tinh thần tích cực!",
            "🎈 Mong mọi việc diễn ra như ý!",
            "🌠 Ước mơ của bạn rất đáng để theo đuổi!",
            "🍀 Hãy bước tiếp với sự tự tin!",
            "🌷 Mỗi ngày bạn đều tiến bộ hơn!",
            "💖 Chúc bạn có thật nhiều bạn bè tốt!",
            "🌈 Hy vọng bạn luôn gặp điều tốt đẹp!",
            "🎀 Chúc bạn một ngày tràn ngập niềm vui!",
            "🌻 Hãy tự hào về bản thân nhé!",
            "⭐ Cảm ơn bạn đã đến đây!",
            "🎶 Chúc bạn luôn giữ nụ cười trên môi!",
            "💫 Điều tuyệt vời đang chờ phía trước!",
            "🍑 Chúc bạn có một ngày thật đáng nhớ!",
            "🌸 Minori luôn tin tưởng bạn!",
            "🩷 Chúc bạn thật nhiều hạnh phúc và bình an!",
            "🌼 Hy vọng hôm nay sẽ là ngày tuyệt nhất của bạn!",
            "🎉 Mỗi ngày đều là cơ hội để tỏa sáng!",
            "💖 Chúc bạn gặp nhiều điều kỳ diệu!",
            "🌟 Hãy luôn là chính mình nhé!",
            "🍀 Minori chúc bạn một ngày thật vui vẻ!",
        ];
    
        pub const EXAM_MESSAGES: &[&str] = &[
            "🌸 Chúc bạn thật bình tĩnh và tự tin trong kỳ thi nhé!",
            "💖 Hãy tin vào những gì bạn đã cố gắng suốt thời gian qua!",
            "⭐ Chúc bạn đạt được số điểm mà mình mong muốn!",
            "🌼 Minori tin rằng bạn sẽ làm được!",
            "✨ Cố gắng hết sức và đừng bỏ cuộc nhé!",
            "🍀 Chúc bạn gặp thật nhiều may mắn trong phòng thi!",
            "📚 Kiến thức đã sẵn sàng rồi, giờ chỉ cần tự tin thôi!",
            "💛 Thi thật tốt nhé, mình luôn cổ vũ bạn!",
            "🌟 Chúc bạn làm bài thật suôn sẻ!",
            "🎓 Hy vọng mọi câu hỏi đều nằm trong phần bạn ôn tập!",
            "🩷 Hãy hít thở thật sâu và làm bài từng bước nhé!",
            "🌈 Chúc bạn giữ được tinh thần thật thoải mái!",
            "🎉 Mong bạn đạt kết quả vượt ngoài mong đợi!",
            "💐 Mỗi nỗ lực của bạn đều sẽ được đền đáp!",
            "🌺 Đừng lo lắng quá, bạn đã chuẩn bị rất tốt rồi!",
            "📖 Chúc bạn nhớ hết những gì đã học!",
            "🌻 Cứ bình tĩnh, thành công sẽ đến!",
            "🍀 Chúc bạn gặp đề thi thật vừa sức!",
            "🌸 Hãy tự tin vì bạn có thể làm được!",
            "✨ Minori gửi bạn thật nhiều may mắn!",
            "💖 Chúc bạn hoàn thành bài thi trong thời gian quy định!",
            "⭐ Đừng quên kiểm tra lại bài trước khi nộp nhé!",
            "🌼 Chúc bạn giữ được phong độ đến phút cuối!",
            "📚 Mọi cố gắng của bạn đều rất đáng quý!",
            "🎀 Hôm nay là ngày để bạn tỏa sáng!",
            "🌷 Chúc bạn đạt điểm thật cao!",
            "🌞 Đừng để áp lực làm mất sự tự tin của mình!",
            "🍑 Chúc bạn luôn sáng suốt khi làm bài!",
            "🌠 Hy vọng kết quả sẽ khiến bạn mỉm cười!",
            "🎵 Chúc bạn có một kỳ thi thật thuận lợi!",
            "💫 Bình tĩnh là chìa khóa của thành công!",
            "🌈 Chúc bạn không bỏ sót bất kỳ câu nào!",
            "🌸 Tin tưởng vào bản thân nhé!",
            "🍀 Chúc bạn gặp thật nhiều câu hỏi quen thuộc!",
            "💛 Hãy phát huy hết khả năng của mình!",
            "📚 Bạn đã cố gắng rất nhiều rồi!",
            "🎉 Minori cổ vũ bạn từ xa nè!",
            "🌟 Chúc bạn làm bài thật chính xác!",
            "🩷 Đừng quên đọc kỹ đề bài nhé!",
            "🌻 Chúc bạn luôn giữ tinh thần lạc quan!",
            "💖 Chỉ cần cố gắng hết sức là đủ rồi!",
            "⭐ Mong bạn sẽ đạt kết quả như mong muốn!",
            "🌺 Hãy biến sự chăm chỉ thành điểm số thật đẹp!",
            "🍀 Chúc bạn thật bình tĩnh trong mọi tình huống!",
            "📖 Chúc bạn nhớ công thức đúng lúc!",
            "🌸 Đừng căng thẳng quá nhé!",
            "✨ Hôm nay nhất định sẽ là một ngày may mắn!",
            "🎀 Chúc bạn hoàn thành bài thi thật xuất sắc!",
            "🌈 Tự tin lên, bạn giỏi hơn mình nghĩ đó!",
            "💛 Chúc bạn luôn giữ được sự tập trung!",
            "🌼 Hy vọng bạn sẽ đạt được mục tiêu của mình!",
            "🎓 Mong bạn có một kỳ thi thật thành công!",
            "🌻 Đừng quên kiểm soát thời gian khi làm bài!",
            "💖 Mỗi câu trả lời đều đưa bạn đến gần thành công hơn!",
            "🍀 Chúc bạn gặp nhiều điều thuận lợi!",
            "🌟 Thi thật tốt nhé!",
            "📚 Kiến thức bạn học sẽ phát huy đúng lúc!",
            "✨ Chúc bạn không bị áp lực!",
            "🌸 Hãy làm bài với nụ cười trên môi!",
            "🎉 Chúc bạn vượt qua mọi thử thách!",
            "💛 Mọi người đều tin tưởng bạn!",
            "🩷 Minori luôn đứng về phía bạn!",
            "🌼 Hãy mạnh dạn trả lời những gì mình biết!",
            "🍀 Chúc bạn có thật nhiều cảm hứng!",
            "⭐ Chúc bạn không mắc lỗi đáng tiếc!",
            "🌺 Đừng quên giữ bình tĩnh nhé!",
            "📖 Bạn chắc chắn sẽ làm được!",
            "🌻 Thành công đang chờ bạn phía trước!",
            "💖 Chúc bạn nhận được kết quả thật xứng đáng!",
            "🎓 Thi cử chỉ là một bước trên hành trình thôi!",
            "✨ Hãy tự hào về những gì mình đã cố gắng!",
            "🌈 Chúc bạn hoàn thành mọi mục tiêu!",
            "🍀 Chúc bạn luôn giữ tinh thần tích cực!",
            "🎀 Hãy tin vào chính mình!",
            "💫 Chúc bạn làm bài thật nhanh và chính xác!",
            "🌸 Hy vọng hôm nay sẽ là ngày tuyệt vời của bạn!",
            "⭐ Chúc bạn có thật nhiều may mắn!",
            "📚 Kiến thức sẽ không phụ lòng người chăm chỉ!",
            "🌻 Đừng bỏ cuộc đến phút cuối nhé!",
            "💖 Mình tin bạn sẽ đạt kết quả tốt!",
            "🍑 Chúc bạn luôn sáng suốt khi lựa chọn đáp án!",
            "🌟 Hãy tự tin bước vào phòng thi!",
            "🎉 Chúc bạn có một trải nghiệm thi cử nhẹ nhàng!",
            "🌼 Chỉ cần cố gắng hết mình là tuyệt lắm rồi!",
            "🩷 Chúc bạn luôn giữ vững tinh thần!",
            "🍀 Hôm nay vận may sẽ mỉm cười với bạn!",
            "🌸 Đừng lo, bạn đã chuẩn bị rất kỹ rồi!",
            "💛 Chúc bạn có thật nhiều năng lượng tích cực!",
            "📖 Mong mọi câu trả lời đều đến đúng lúc!",
            "🌺 Chúc bạn không bị hồi hộp quá!",
            "✨ Thành công chắc chắn sẽ đến với người nỗ lực!",
            "🎀 Hãy bình tĩnh và tin vào bản thân!",
            "🌈 Chúc bạn đạt điểm số thật ấn tượng!",
            "⭐ Mình luôn cổ vũ bạn hết mình!",
            "🌻 Chúc bạn thi đâu thắng đó!",
            "💖 Mong bạn mỉm cười thật tươi khi nhận kết quả!",
            "🍀 Chúc bạn hoàn thành kỳ thi với kết quả tốt nhất!",
            "🎓 Minori chúc bạn thành công trên mọi chặng đường học tập!",
        ];
    }
}

mod gacha_image {
    use futures::future::try_join_all;
    use image::imageops::{self, FilterType};
    use image::ImageFormat;
    use std::io::Cursor;
    use std::path::Path;
    use std::time::Duration;

    use crate::data::cards::find_card;

    const CARD_WIDTH: u32 = 253;
    const CARD_HEIGHT: u32 = 176;

    const POSITIONS: [(i64, i64); 10] = [
        // Hàng trên
        (172, 242),
        (442, 242),
        (711, 242),
        (980, 242),
        (1250, 242),
        // Hàng dưới
        (172, 480),
        (442, 480),
        (711, 480),
        (980, 480),
        (1250, 480),
    ];

    fn resolve_bg_path() -> &'static Path {
        let primary = Path::new("discordbot/assets/bggc.png");
        if primary.exists() {
            primary
        } else {
            Path::new("assets/bggc.png")
        }
    }

    /// Downloads 10 card images concurrently, resizes them to 253x176, composites them onto
    /// `bggc.png`, and encodes the resulting grid as PNG bytes.
    pub async fn create_gacha_grid(
        results: &[&'static str],
        http: &reqwest::Client,
    ) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
        let fetch_futures = results.iter().map(|card_key| {
            let card = find_card(card_key);
            async move {
                let card = card.ok_or_else(|| format!("Unknown card key: {card_key}"))?;
                let bytes = http
                    .get(card.image)
                    .header("User-Agent", "Mozilla/5.0")
                    .timeout(Duration::from_secs(10))
                    .send()
                    .await?
                    .error_for_status()?
                    .bytes()
                    .await?;
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(bytes)
            }
        });

        let downloaded_images = try_join_all(fetch_futures).await?;

        // Perform CPU-bound image decoding, resizing, and PNG encoding on Tokio's blocking pool.
        let png_bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, image::ImageError> {
            let mut canvas = image::open(resolve_bg_path())?.to_rgba8();

            for (index, img_bytes) in downloaded_images.into_iter().enumerate() {
                if index >= POSITIONS.len() {
                    break;
                }
                let decoded = image::load_from_memory(&img_bytes)?;
                let resized = decoded.resize_exact(CARD_WIDTH, CARD_HEIGHT, FilterType::Lanczos3);
                let rgba = resized.to_rgba8();
                let (x, y) = POSITIONS[index];
                imageops::overlay(&mut canvas, &rgba, x, y);
            }

            let mut output = Vec::new();
            let mut cursor = Cursor::new(&mut output);
            image::DynamicImage::ImageRgba8(canvas).write_to(&mut cursor, ImageFormat::Png)?;
            Ok(output)
        })
        .await??;

        Ok(png_bytes)
    }
}

mod commands {
    pub mod info {
        use std::time::Duration;
    
        use futures::StreamExt;
        use poise::serenity_prelude::{
            self as serenity, AutocompleteChoice, ButtonStyle, ComponentInteractionCollector,
            CreateActionRow, CreateButton, CreateEmbed, CreateEmbedFooter, CreateInteractionResponse,
            CreateInteractionResponseMessage,
        };
        use rand::seq::SliceRandom;
    
        use crate::data::characters::{find_character, Character, CHARACTERS, MINORI_MAIN_IMAGE};
        use crate::data::messages::{EXAM_MESSAGES, GREETINGS};
        use crate::data::{DEFAULT_EMBED_COLOR, MINORI_EMOJI};
        use crate::state::{Context, Error};
    
        /// Kiểm tra độ trễ của mình
        #[poise::command(slash_command)]
        pub async fn ping(ctx: Context<'_>) -> Result<(), Error> {
            let latency = ctx.ping().await.as_millis();
            ctx.say(format!("{MINORI_EMOJI}\nĐộ trễ hiện tại là: {latency}ms nhóoo"))
                .await?;
            Ok(())
        }
    
        /// Giới thiệu về Minori Bot
        #[poise::command(slash_command)]
        pub async fn gioi_thieu(ctx: Context<'_>) -> Result<(), Error> {
            let embed = CreateEmbed::new()
                .title(format!("{MINORI_EMOJI} Giới thiệu về mình"))
                .description(format!(
                    "Mina-san konichiwa! Mình là Minori Hanasato nèee!\nMột số lệnh mà hiện tại bạn có thể dùng nèee {MINORI_EMOJI}"
                ))
                .color(DEFAULT_EMBED_COLOR)
                .field(
                    "🤖 Lệnh Bot",
                    "• /ping\n• /loi_chao\n• /loi_chuc_thi_cu\n• /nhan_vat\n• /gioi_thieu\n• /kick\n• /mute\n• /unmute",
                    false,
                )
                .field(
                    "🎮 Lệnh Game",
                    "• /profile\n• /daily\n• /play_solo\n• /tim_kiem_nhac\n• /gacha\n• /inventory",
                    false,
                )
                .thumbnail(MINORI_MAIN_IMAGE)
                .footer(CreateEmbedFooter::new("Cảm ơn bạn đã sử dụng Minori Bot!"));
    
            ctx.send(poise::CreateReply::default().embed(embed)).await?;
            Ok(())
        }
    
        /// Lời chào ngẫu nhiên từ Minori
        #[poise::command(slash_command)]
        pub async fn loi_chao(ctx: Context<'_>) -> Result<(), Error> {
            let greeting = {
                let mut rng = rand::thread_rng();
                *GREETINGS.choose(&mut rng).unwrap_or(&GREETINGS[0])
            };
    
            let embed = CreateEmbed::new()
                .title(format!("{MINORI_EMOJI} Xin chào!"))
                .description(greeting)
                .color(DEFAULT_EMBED_COLOR)
                .thumbnail(MINORI_MAIN_IMAGE)
                .footer(CreateEmbedFooter::new("Minori luôn ở đây để cổ vũ bạn! 💖"));
    
            ctx.send(poise::CreateReply::default().embed(embed)).await?;
            Ok(())
        }
    
        /// Nhận lời chúc thi cử từ Minori
        #[poise::command(slash_command)]
        pub async fn loi_chuc_thi_cu(ctx: Context<'_>) -> Result<(), Error> {
            let message = {
                let mut rng = rand::thread_rng();
                *EXAM_MESSAGES.choose(&mut rng).unwrap_or(&EXAM_MESSAGES[0])
            };
    
            let embed = CreateEmbed::new()
                .title("🎓 Lời chúc thi cử")
                .description(message)
                .color(DEFAULT_EMBED_COLOR)
                .footer(CreateEmbedFooter::new(
                    "💖 Minori sẽ luôn ở đây để cổ vũ bạn. Chúc bạn thi thật tốt nhé!",
                ));
    
            ctx.send(poise::CreateReply::default().embed(embed)).await?;
            Ok(())
        }
    
        fn make_character_embed(char_data: &Character, index: usize) -> CreateEmbed {
            let mut embed = CreateEmbed::new()
                .title(char_data.name)
                .description(char_data.info)
                .color(char_data.color)
                .field("🎤 Unit", char_data.unit, true)
                .field("🎂 Birthday", char_data.birthday, true)
                .field("💖 Quote", char_data.quote, false);
    
            if let Some(url) = char_data.images.get(index) {
                embed = embed.image(*url);
            }
    
            if char_data.images.len() > 1 {
                let mut footer_text = format!("Ảnh {}/{}", index + 1, char_data.images.len());
                if let Some(caption) = char_data.captions.get(index) {
                    footer_text.push_str(&format!(" • {caption}"));
                }
                embed = embed.footer(CreateEmbedFooter::new(footer_text));
            } else {
                embed = embed.footer(CreateEmbedFooter::new("Project SEKAI Character Information"));
            }
    
            embed
        }
    
        async fn autocomplete_character<'a>(
            _ctx: Context<'a>,
            partial: &'a str,
        ) -> Vec<AutocompleteChoice> {
            let query = partial.to_lowercase();
            CHARACTERS
                .iter()
                .filter(|c| c.name.to_lowercase().contains(&query))
                .take(25)
                .map(|c| AutocompleteChoice::new(c.name, c.key))
                .collect()
        }
    
        /// Xem thông tin nhân vật
        #[poise::command(slash_command)]
        pub async fn nhan_vat(
            ctx: Context<'_>,
            #[description = "Tên nhân vật"]
            #[autocomplete = "autocomplete_character"]
            nhan_vat: String,
        ) -> Result<(), Error> {
            let Some(char_data) = find_character(&nhan_vat) else {
                ctx.send(
                    poise::CreateReply::default()
                        .content("❌ Nhân vật này chưa có dữ liệu.")
                        .ephemeral(true),
                )
                .await?;
                return Ok(());
            };
    
            if char_data.images.len() <= 1 {
                let embed = make_character_embed(char_data, 0);
                ctx.send(poise::CreateReply::default().embed(embed)).await?;
                return Ok(());
            }
    
            let mut index = 0usize;
            let total = char_data.images.len();
    
            let buttons = vec![CreateActionRow::Buttons(vec![
                CreateButton::new("char_prev")
                    .emoji('⬅')
                    .style(ButtonStyle::Secondary),
                CreateButton::new("char_next")
                    .emoji('➡')
                    .style(ButtonStyle::Secondary),
            ])];
    
            let handle = ctx
                .send(
                    poise::CreateReply::default()
                        .embed(make_character_embed(char_data, index))
                        .components(buttons.clone()),
                )
                .await?;
    
            let message = handle.message().await?;
    
            let mut collector = ComponentInteractionCollector::new(ctx.serenity_context())
                .message_id(message.id)
                .timeout(Duration::from_secs(120))
                .stream();
    
            while let Some(interaction) = collector.next().await {
                match interaction.data.custom_id.as_str() {
                    "char_prev" => {
                        index = if index == 0 { total - 1 } else { index - 1 };
                    }
                    "char_next" => {
                        index = (index + 1) % total;
                    }
                    _ => continue,
                }
    
                let response = CreateInteractionResponse::UpdateMessage(
                    CreateInteractionResponseMessage::new()
                        .embed(make_character_embed(char_data, index))
                        .components(buttons.clone()),
                );
                let _ = interaction
                    .create_response(ctx.serenity_context(), response)
                    .await;
            }
    
            Ok(())
        }
    }

    pub mod game {
        use std::collections::HashSet;
        use std::path::Path;
        use std::time::Duration;
    
        use chrono::{Duration as ChronoDuration, Utc};
        use futures::StreamExt;
        use poise::serenity_prelude::{
            ComponentInteractionCollector, ComponentInteractionDataKind, CreateActionRow, CreateAttachment,
            CreateEmbed, CreateEmbedFooter, CreateInteractionResponse, CreateInteractionResponseMessage,
            CreateSelectMenu, CreateSelectMenuKind, CreateSelectMenuOption,
        };
        use rand::Rng;
    
        use crate::data::cards::{find_card, roll_card};
        use crate::data::songs::{DifficultyChoice, MusicChoice, SongChoice};
        use crate::data::DEFAULT_EMBED_COLOR;
        use crate::gacha_image::create_gacha_grid;
        use crate::state::{check_and_set_cooldown, Context, Error};
    
        #[derive(Debug, Clone, Copy, poise::ChoiceParameter)]
        pub enum GachaAmount {
            #[name = "x1"]
            X1,
            #[name = "x10"]
            X10,
        }
    
        impl GachaAmount {
            fn rolls(self) -> usize {
                match self {
                    Self::X1 => 1,
                    Self::X10 => 10,
                }
            }
        }
    
        /// Xem hồ sơ của bạn
        #[poise::command(slash_command)]
        pub async fn profile(ctx: Context<'_>) -> Result<(), Error> {
            let author = ctx.author();
            let user = ctx.data().db.get_user(author.id.get()).await?;
    
            let total = user.clear_count + user.fail_count;
            let clear_rate = if total > 0 {
                ((user.clear_count as f64 / total as f64) * 100.0 * 100.0).round() / 100.0
            } else {
                0.0
            };
    
            let embed = CreateEmbed::new()
                .title(format!("📖 Hồ sơ của {}", author.display_name()))
                .color(DEFAULT_EMBED_COLOR)
                .thumbnail(author.face())
                .field("💎 Đá", user.gems.to_string(), false)
                .field("🎵 Solo đã chơi", user.solo_count.to_string(), true)
                .field("✅ Clear", user.clear_count.to_string(), true)
                .field("❌ Fail", user.fail_count.to_string(), true)
                .field("🏆 Tỉ lệ Clear", format!("{clear_rate}%"), false)
                .footer(CreateEmbedFooter::new("Minori luôn cổ vũ bạn! 💖"));
    
            ctx.send(poise::CreateReply::default().embed(embed)).await?;
            Ok(())
        }
    
        /// Nhận đá hằng ngày
        #[poise::command(slash_command)]
        pub async fn daily(ctx: Context<'_>) -> Result<(), Error> {
            let mut user = ctx.data().db.get_user(ctx.author().id.get()).await?;
    
            let today = (Utc::now() + ChronoDuration::hours(7))
                .format("%Y-%m-%d")
                .to_string();
    
            if user.daily == today {
                ctx.say("❌ Hôm nay bạn đã nhận Daily rồi!").await?;
                return Ok(());
            }
    
            let gems = {
                let mut rng = rand::thread_rng();
                rng.gen_range(367..=3670)
            };
    
            user.gems += gems;
            user.daily = today;
            ctx.data().db.update_user(&user).await?;
    
            let embed = CreateEmbed::new()
                .title("🎁 Daily Reward")
                .description(format!("Bạn nhận được **{gems} 💎**"))
                .color(DEFAULT_EMBED_COLOR);
    
            ctx.send(poise::CreateReply::default().embed(embed)).await?;
            Ok(())
        }
    
        /// Quay thẻ Project SEKAI
        #[poise::command(slash_command)]
        pub async fn gacha(
            ctx: Context<'_>,
            #[description = "Số lần quay"] amount: GachaAmount,
        ) -> Result<(), Error> {
            let user_id = ctx.author().id.get();
    
            if let Some(remaining) =
                check_and_set_cooldown(&ctx.data().gacha_cooldowns, user_id, Duration::from_secs(10))
            {
                ctx.send(
                    poise::CreateReply::default()
                        .content(format!("⏳ Vui lòng chờ {remaining:.1} giây trước khi quay tiếp."))
                        .ephemeral(true),
                )
                .await?;
                return Ok(());
            }
    
            let rolls = amount.rolls();
            let cost = 300 * rolls as i32;
    
            let mut user = ctx.data().db.get_user(user_id).await?;
            if user.gems < cost {
                ctx.say(format!("❌ Bạn cần {cost} 💎 để quay gacha x{rolls}."))
                    .await?;
                return Ok(());
            }
    
            ctx.defer().await?;
    
            user.gems -= cost;
            let mut inventory = ctx.data().db.get_inventory(user_id).await?;
    
            let rolled_cards: Vec<_> = (0..rolls).map(|_| roll_card()).collect();
    
            let mut duplicate_count = 0i32;
            for card in &rolled_cards {
                if inventory.iter().any(|id| id == card.id) {
                    duplicate_count += 1;
                    user.gems += 150;
                } else {
                    ctx.data().db.add_card(user_id, card.id).await?;
                    inventory.push(card.id.to_string());
                }
            }
    
            ctx.data().db.update_user(&user).await?;
    
            let mut result_text = String::new();
            for card in &rolled_cards {
                result_text.push_str(&format!(
                    "⭐ {}\n   {} • {}\n\n",
                    card.name, card.rarity, card.character
                ));
            }
    
            let mut embed = CreateEmbed::new()
                .title(format!("🎊 Gacha x{rolls}"))
                .description(result_text)
                .color(DEFAULT_EMBED_COLOR)
                .field("💎 Đá đã tiêu", cost.to_string(), true)
                .field("💎 Đá còn lại", user.gems.to_string(), true);
    
            if duplicate_count > 0 {
                embed = embed.field(
                    "♻️ Card trùng",
                    format!("{duplicate_count} card\n+{} 💎", duplicate_count * 150),
                    false,
                );
            }
    
            embed = embed.footer(CreateEmbedFooter::new(
                "Chúc bạn may mắn ở lần quay tiếp theo! ✨",
            ));
    
            if rolls == 10 {
                let card_ids: Vec<&'static str> = rolled_cards.iter().map(|c| c.id).collect();
                let png_bytes = create_gacha_grid(&card_ids, &ctx.data().http).await?;
                let attachment = CreateAttachment::bytes(png_bytes, "gacha10.png");
                embed = embed.image("attachment://gacha10.png");
    
                ctx.send(
                    poise::CreateReply::default()
                        .embed(embed)
                        .attachment(attachment),
                )
                .await?;
            } else if let Some(last_card) = rolled_cards.last() {
                embed = embed.image(last_card.image);
                ctx.send(poise::CreateReply::default().embed(embed)).await?;
            }
    
            Ok(())
        }
    
        /// Test ảnh gacha x10
        #[poise::command(slash_command)]
        pub async fn test_gacha(ctx: Context<'_>) -> Result<(), Error> {
            ctx.defer().await?;
    
            let results: Vec<&'static str> = (0..10).map(|_| roll_card().id).collect();
            let png_bytes = create_gacha_grid(&results, &ctx.data().http).await?;
            let attachment = CreateAttachment::bytes(png_bytes, "test_gacha.png");
    
            ctx.send(poise::CreateReply::default().attachment(attachment))
                .await?;
            Ok(())
        }
    
        /// Xem bộ sưu tập thẻ của bạn
        #[poise::command(slash_command)]
        pub async fn inventory(ctx: Context<'_>) -> Result<(), Error> {
            let owned_cards = ctx.data().db.get_inventory(ctx.author().id.get()).await?;
    
            if owned_cards.is_empty() {
                ctx.say("📦 Bạn chưa sở hữu card nào.").await?;
                return Ok(());
            }
    
            let mut seen = HashSet::new();
            let mut options = Vec::new();
            for card_id in &owned_cards {
                if !seen.insert(card_id.as_str()) {
                    continue;
                }
                if let Some(card) = find_card(card_id) {
                    let label: String = card.name.chars().take(100).collect();
                    let desc: String = format!("{} | {}", card.rarity, card.character)
                        .chars()
                        .take(100)
                        .collect();
                    options.push(CreateSelectMenuOption::new(label, card.id).description(desc));
                    if options.len() >= 25 {
                        break;
                    }
                }
            }
    
            if options.is_empty() {
                ctx.say("📦 Bạn chưa sở hữu card nào hợp lệ.").await?;
                return Ok(());
            }
    
            let select_menu = CreateSelectMenu::new(
                "inventory_select",
                CreateSelectMenuKind::String { options },
            )
            .placeholder("Chọn card để xem ảnh...");
    
            let components = vec![CreateActionRow::SelectMenu(select_menu)];
    
            let embed = CreateEmbed::new()
                .title(format!("📦 Inventory của {}", ctx.author().display_name()))
                .description("Chọn một card bên dưới để xem ảnh.")
                .color(0x4FC3F7)
                .footer(CreateEmbedFooter::new(format!(
                    "Tổng số card: {}",
                    owned_cards.len()
                )));
    
            let handle = ctx
                .send(
                    poise::CreateReply::default()
                        .embed(embed)
                        .components(components.clone()),
                )
                .await?;
    
            let message = handle.message().await?;
    
            let mut collector = ComponentInteractionCollector::new(ctx.serenity_context())
                .message_id(message.id)
                .timeout(Duration::from_secs(300))
                .stream();
    
            while let Some(interaction) = collector.next().await {
                if let ComponentInteractionDataKind::StringSelect { values } = &interaction.data.kind {
                    if let Some(card_id) = values.first() {
                        if let Some(card) = find_card(card_id) {
                            let card_embed = CreateEmbed::new()
                                .title(card.name)
                                .description(format!("{}\n{}", card.rarity, card.character))
                                .color(DEFAULT_EMBED_COLOR)
                                .image(card.image);
    
                            let response = CreateInteractionResponse::UpdateMessage(
                                CreateInteractionResponseMessage::new()
                                    .embed(card_embed)
                                    .components(components.clone()),
                            );
                            let _ = interaction
                                .create_response(ctx.serenity_context(), response)
                                .await;
                        }
                    }
                }
            }
    
            Ok(())
        }
    
        /// Chơi Solo Live để nhận đá
        #[poise::command(slash_command)]
        pub async fn play_solo(
            ctx: Context<'_>,
            #[description = "Bài hát"] song: SongChoice,
            #[description = "Độ khó"] difficulty: DifficultyChoice,
        ) -> Result<(), Error> {
            let user_id = ctx.author().id.get();
    
            if let Some(remaining) = check_and_set_cooldown(
                &ctx.data().play_solo_cooldowns,
                user_id,
                Duration::from_secs(5),
            ) {
                ctx.send(
                    poise::CreateReply::default()
                        .content(format!("⏳ Vui lòng chờ {remaining:.1} giây trước khi chơi tiếp."))
                        .ephemeral(true),
                )
                .await?;
                return Ok(());
            }
    
            let mut user = ctx.data().db.get_user(user_id).await?;
            let level = song.level(difficulty);
            let reward = difficulty.reward();
    
            let is_clear = {
                let mut rng = rand::thread_rng();
                rng.gen::<f64>() < 0.763
            };
    
            let mut embed = if is_clear {
                user.clear_count += 1;
                user.gems += reward;
    
                CreateEmbed::new()
                    .title("🎵 Solo Live - CLEAR")
                    .description(format!(
                        "Bạn đã hoàn thành **{}** ({})",
                        song.display_name(),
                        difficulty.display_name()
                    ))
                    .color(0x57F287)
                    .field("💎 Đá nhận được", format!("+{reward}"), true)
            } else {
                user.fail_count += 1;
    
                CreateEmbed::new()
                    .title("💀 Solo Live - FAILED")
                    .description(format!(
                        "Bạn đã thất bại ở **{}** ({})",
                        song.display_name(),
                        difficulty.display_name()
                    ))
                    .color(0xED4245)
                    .field("💖 An ủi", "Bạn không bị mất đá nào!", false)
            };
    
            user.solo_count += 1;
            ctx.data().db.update_user(&user).await?;
    
            embed = embed
                .field("📈 Độ khó", level.to_string(), false)
                .field("💖 Tổng đá hiện tại", user.gems.to_string(), false);
    
            ctx.send(poise::CreateReply::default().embed(embed)).await?;
            Ok(())
        }
    
        /// Tìm kiếm nhạc của game
        #[poise::command(slash_command)]
        pub async fn tim_kiem_nhac(
            ctx: Context<'_>,
            #[description = "Bài hát"] bai_hat: MusicChoice,
        ) -> Result<(), Error> {
            let found_path = bai_hat
                .candidate_paths()
                .iter()
                .find(|p| Path::new(p).is_file());
    
            let Some(path) = found_path else {
                ctx.send(
                    poise::CreateReply::default()
                        .content("❌ Không tìm thấy file nhạc.")
                        .ephemeral(true),
                )
                .await?;
                return Ok(());
            };
    
            let attachment = CreateAttachment::path(path).await?;
            ctx.send(
                poise::CreateReply::default()
                    .content(format!("🎶 **{}**", bai_hat.title()))
                    .attachment(attachment),
            )
            .await?;
    
            Ok(())
        }
    }

    pub mod moderation {
        use chrono::{Duration as ChronoDuration, Utc};
        use poise::serenity_prelude::{self as serenity, EditMember, UserId};
    
        use crate::state::{Context, Error};
    
        /// Checks owner / self / bot-role-hierarchy rules shared across moderation commands.
        /// Returns `Ok(guild_id)` if allowed, or sends an ephemeral error and returns `Err(())`.
        async fn validate_moderation_target(
            ctx: Context<'_>,
            target: &serenity::Member,
            allow_self: bool,
            self_msg: &str,
            owner_msg: &str,
        ) -> Result<Result<serenity::GuildId, ()>, Error> {
            let Some(guild_id) = ctx.guild_id() else {
                ctx.send(
                    poise::CreateReply::default()
                        .content("❌ Lệnh này chỉ dùng được trong máy chủ.")
                        .ephemeral(true),
                )
                .await?;
                return Ok(Err(()));
            };
    
            let author_member = ctx.author_member().await;
            let bot_id: UserId = ctx.framework().bot_id;
    
            // Extract cached values in a short scope so `GuildRef` is never held across `.await`.
            let (is_admin, owner_id, bot_top_pos, target_top_pos) = {
                let Some(guild) = ctx.guild() else {
                    ctx.send(
                        poise::CreateReply::default()
                            .content("❌ Không thể lấy thông tin máy chủ từ cache.")
                            .ephemeral(true),
                    )
                    .await?;
                    return Ok(Err(()));
                };
    
                #[allow(deprecated)]
                let is_admin = author_member
                    .as_deref()
                    .map(|m| guild.member_permissions(m).administrator())
                    .unwrap_or(false);
    
                let bot_pos = guild
                    .members
                    .get(&bot_id)
                    .and_then(|m| m.highest_role_info(&ctx.serenity_context().cache))
                    .map(|(_, pos)| pos);
    
                let target_pos = target
                    .highest_role_info(&ctx.serenity_context().cache)
                    .map(|(_, pos)| pos)
                    .unwrap_or(0);
    
                (is_admin, guild.owner_id, bot_pos, target_pos)
            };
    
            if !is_admin {
                ctx.send(
                    poise::CreateReply::default()
                        .content("❌ Chỉ quản trị viên (Administrator) mới có thể sử dụng lệnh này.")
                        .ephemeral(true),
                )
                .await?;
                return Ok(Err(()));
            }
    
            if !allow_self && target.user.id == ctx.author().id {
                ctx.send(
                    poise::CreateReply::default()
                        .content(self_msg)
                        .ephemeral(true),
                )
                .await?;
                return Ok(Err(()));
            }
    
            if target.user.id == owner_id {
                ctx.send(
                    poise::CreateReply::default()
                        .content(owner_msg)
                        .ephemeral(true),
                )
                .await?;
                return Ok(Err(()));
            }
    
            let Some(bot_pos) = bot_top_pos else {
                ctx.send(
                    poise::CreateReply::default()
                        .content("❌ Vai trò của mình thấp hơn hoặc bằng thành viên này.")
                        .ephemeral(true),
                )
                .await?;
                return Ok(Err(()));
            };
    
            if target_top_pos >= bot_pos {
                ctx.send(
                    poise::CreateReply::default()
                        .content("❌ Vai trò của mình thấp hơn hoặc bằng thành viên này.")
                        .ephemeral(true),
                )
                .await?;
                return Ok(Err(()));
            }
    
            Ok(Ok(guild_id))
        }
    
        fn is_forbidden(err: &serenity::Error) -> bool {
            matches!(
                err,
                serenity::Error::Http(serenity::HttpError::UnsuccessfulRequest(resp))
                    if resp.status_code.as_u16() == 403
            )
        }
    
        /// Kick một thành viên khỏi máy chủ
        #[poise::command(slash_command, guild_only)]
        pub async fn kick(
            ctx: Context<'_>,
            #[description = "Thành viên cần kick"] member: serenity::Member,
            #[description = "Lý do"] reason: Option<String>,
        ) -> Result<(), Error> {
            let reason = reason.unwrap_or_else(|| "Không có lý do".to_string());
    
            let Ok(_guild_id) = validate_moderation_target(
                ctx,
                &member,
                false,
                "❌ Bạn không thể kick chính mình.",
                "❌ Không thể kick chủ server.",
            )
            .await?
            else {
                return Ok(());
            };
    
            match member.kick_with_reason(&ctx.http(), &reason).await {
                Ok(()) => {
                    ctx.say(format!(
                        "👢 Đã kick <@{}>\n📝 Lý do: {reason}",
                        member.user.id
                    ))
                    .await?;
                }
                Err(err) if is_forbidden(&err) => {
                    ctx.send(
                        poise::CreateReply::default()
                            .content("❌ Mình không có quyền kick thành viên này.")
                            .ephemeral(true),
                    )
                    .await?;
                }
                Err(err) => {
                    ctx.send(
                        poise::CreateReply::default()
                            .content(format!("❌ Đã xảy ra lỗi: {err}"))
                            .ephemeral(true),
                    )
                    .await?;
                }
            }
    
            Ok(())
        }
    
        /// Timeout (mute) một thành viên
        #[poise::command(slash_command, guild_only)]
        pub async fn mute(
            ctx: Context<'_>,
            #[description = "Thành viên cần mute"] member: serenity::Member,
            #[description = "Số phút mute (1 - 40320)"]
            #[min = 1]
            #[max = 40320]
            minutes: i64,
            #[description = "Lý do"] reason: Option<String>,
        ) -> Result<(), Error> {
            let reason = reason.unwrap_or_else(|| "Không có lý do".to_string());
    
            let Ok(guild_id) = validate_moderation_target(
                ctx,
                &member,
                false,
                "❌ Bạn không thể mute chính mình.",
                "❌ Không thể mute chủ server.",
            )
            .await?
            else {
                return Ok(());
            };
    
            let until = (Utc::now() + ChronoDuration::minutes(minutes)).to_rfc3339();
            let builder = EditMember::new()
                .disable_communication_until(until)
                .audit_log_reason(&reason);
    
            match guild_id
                .edit_member(&ctx.http(), member.user.id, builder)
                .await
            {
                Ok(_) => {
                    ctx.say(format!(
                        "🔇 Đã mute <@{}> trong **{minutes} phút**.\n📝 Lý do: {reason}",
                        member.user.id
                    ))
                    .await?;
                }
                Err(err) if is_forbidden(&err) => {
                    ctx.send(
                        poise::CreateReply::default()
                            .content("❌ Mình không có quyền mute thành viên này.")
                            .ephemeral(true),
                    )
                    .await?;
                }
                Err(err) => {
                    ctx.send(
                        poise::CreateReply::default()
                            .content(format!("❌ Đã xảy ra lỗi: {err}"))
                            .ephemeral(true),
                    )
                    .await?;
                }
            }
    
            Ok(())
        }
    
        /// Bỏ timeout (unmute) một thành viên
        #[poise::command(slash_command, guild_only)]
        pub async fn unmute(
            ctx: Context<'_>,
            #[description = "Thành viên cần bỏ mute"] member: serenity::Member,
        ) -> Result<(), Error> {
            let Ok(guild_id) = validate_moderation_target(
                ctx,
                &member,
                true,
                "",
                "❌ Không thể bỏ mute chủ server.",
            )
            .await?
            else {
                return Ok(());
            };
    
            let builder = EditMember::new()
                .enable_communication()
                .audit_log_reason("Unmute");
    
            match guild_id
                .edit_member(&ctx.http(), member.user.id, builder)
                .await
            {
                Ok(_) => {
                    ctx.say(format!("🔊 Đã bỏ mute cho <@{}>.", member.user.id))
                        .await?;
                }
                Err(err) if is_forbidden(&err) => {
                    ctx.send(
                        poise::CreateReply::default()
                            .content("❌ Mình không có quyền bỏ mute thành viên này.")
                            .ephemeral(true),
                    )
                    .await?;
                }
                Err(err) => {
                    ctx.send(
                        poise::CreateReply::default()
                            .content(format!("❌ Đã xảy ra lỗi: {err}"))
                            .ephemeral(true),
                    )
                    .await?;
                }
            }
    
            Ok(())
        }
    }

    use crate::state::{Data, Error};
    pub fn all_commands() -> Vec<poise::Command<Data, Error>> {
        vec![
            info::ping(), info::gioi_thieu(), info::loi_chao(), info::loi_chuc_thi_cu(), info::nhan_vat(),
            game::profile(), game::daily(), game::gacha(), game::test_gacha(), game::inventory(), game::play_solo(), game::tim_kiem_nhac(),
            moderation::kick(), moderation::mute(), moderation::unmute(),
        ]
    }
}

use poise::serenity_prelude::{self as serenity, ActivityData, GatewayIntents, OnlineStatus};

use crate::db::Database;
use crate::state::{Data, Error};

async fn on_error(error: poise::FrameworkError<'_, Data, Error>) {
    match error {
        poise::FrameworkError::Command { error, ctx, .. } => {
            eprintln!("\n===== ERROR in /{} =====", ctx.command().name);
            eprintln!("{error:?}");
            let _ = ctx
                .send(
                    poise::CreateReply::default()
                        .content("❌ Đã xảy ra lỗi.")
                        .ephemeral(true),
                )
                .await;
        }
        other => {
            if let Err(err) = poise::builtins::on_error(other).await {
                eprintln!("Lỗi khi xử lý framework error: {err:?}");
            }
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    let _ = dotenvy::dotenv();

    // Khởi động web server keep-alive
    keep_alive::spawn_keep_alive();

    // Kiểm tra và kết nối PostgreSQL
    let database_url = std::env::var("DATABASE_URL")
        .map_err(|_| "Không tìm thấy DATABASE_URL trong Environment Variables.")?;

    println!("========================================");
    println!("DATABASE_URL ĐÃ ĐƯỢC NẠP");
    println!("========================================");

    let db = match Database::connect(&database_url).await {
        Ok(db) => {
            println!("========================================");
            println!("KẾT NỐI POSTGRESQL THÀNH CÔNG");
            println!("========================================");
            db
        }
        Err(err) => {
            eprintln!("LỖI POSTGRESQL: {err}");
            return Err(err.into());
        }
    };

    // Kiểm tra DISCORD_TOKEN
    let token = std::env::var("DISCORD_TOKEN").map_err(|_| "Không tìm thấy DISCORD_TOKEN.")?;

    println!("========================================");
    println!("ĐANG KHỞI ĐỘNG MINORI BOT (RUST)");
    println!("========================================");
    println!("TOKEN OK");
    println!("STARTING BOT...");

    let intents = GatewayIntents::non_privileged() | GatewayIntents::GUILD_MEMBERS;

    let framework = poise::Framework::builder()
        .options(poise::FrameworkOptions {
            commands: commands::all_commands(),
            on_error: |error| Box::pin(on_error(error)),
            ..Default::default()
        })
        .setup(move |ctx, ready, framework| {
            Box::pin(async move {
                println!("CONNECTED TO DISCORD");
                println!("========================================");
                println!("ON_READY CALLED");
                println!("========================================");
                println!("BOT USER = {}", ready.user.tag());

                ctx.set_presence(
                    Some(ActivityData::custom(
                        "💖 Không mất user data, TÀY rồi :( ",
                    )),
                    OnlineStatus::Idle,
                );

                poise::builtins::register_globally(ctx, &framework.options().commands).await?;
                println!(
                    "Đã đồng bộ {} slash command.",
                    framework.options().commands.len()
                );
                for cmd in &framework.options().commands {
                    println!(" - {}", cmd.name);
                }

                println!("========================================");
                println!("BOT ĐÃ SẴN SÀNG");
                println!("Tên bot: {}", ready.user.tag());
                println!("ID bot: {}", ready.user.id);
                println!("Đang ở {} máy chủ", ready.guilds.len());
                println!("========================================");

                Ok(Data::new(db))
            })
        })
        .build();

    let mut client = serenity::ClientBuilder::new(token, intents)
        .framework(framework)
        .await?;

    client.start().await?;
    Ok(())
}
