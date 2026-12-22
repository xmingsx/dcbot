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

            let row = sqlx::query(
                r#"
                SELECT user_id, gems, daily, solo_count, clear_count, fail_count
                FROM users
                WHERE user_id = $1
                "#,
            )
            .bind(&uid)
            .fetch_optional(&self.pool)
            .await?;

            let row = match row {
                Some(row) => row,
                None => {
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

                    sqlx::query(
                        r#"
                        SELECT user_id, gems, daily, solo_count, clear_count, fail_count
                        FROM users
                        WHERE user_id = $1
                        "#,
                    )
                    .bind(&uid)
                    .fetch_one(&self.pool)
                    .await?
                }
            };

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

        const MIKU_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/5/59/Happy_Anniversary%21%21_2026_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20260826150621",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ea/Happy_Anniversary%21%21_2025_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20250830150323",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4b/Happy_Anniversary%21%21_2024_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20240830150029",
            "https://static.wikia.nocookie.net/projectsekai/images/6/64/Happy_Anniversary%21%21_2023_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20231110231458",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1c/Happy_Anniversary%21%21_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20220830162054",
            "https://static.wikia.nocookie.net/projectsekai/images/8/83/A_Future_We_Can_Walk_Toward_Together_T.png/revision/latest/scale-to-width-down/800?cb=20260930031251",
            "https://static.wikia.nocookie.net/projectsekai/images/8/86/First_Class_Meeting_In_A_While.png/revision/latest/scale-to-width-down/800?cb=20260829065354",
            "https://static.wikia.nocookie.net/projectsekai/images/0/02/That_Glint_In_Your_Eye_T.png/revision/latest/scale-to-width-down/800?cb=20241211030029",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4c/A_Close_Interview_With_Miku%21_T.png/revision/latest/scale-to-width-down/800?cb=20260630031418",
            "https://static.wikia.nocookie.net/projectsekai/images/7/74/The_Joy_Of_Being_Able_To_Help_T.png/revision/latest/scale-to-width-down/800?cb=20260418031718",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cf/Favorite_Clothes_T.png/revision/latest/scale-to-width-down/800?cb=20260320030028",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e0/Repayment_In_Ice_Cream_T.png/revision/latest/scale-to-width-down/800?cb=20251031095603",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d3/Time_For_A_Break.png/revision/latest/scale-to-width-down/800?cb=20250930060006",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8f/A_Guiding_Song_T.png/revision/latest/scale-to-width-down/800?cb=20250919040320",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b4/A_Precious_Promise_T.png/revision/latest/scale-to-width-down/800?cb=20250906030314",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d7/So_Hoppy_To_See_You%21_T.png/revision/latest/scale-to-width-down/800?cb=20250830070650",
            "https://static.wikia.nocookie.net/projectsekai/images/9/96/An_Imminent_Threat_T.png/revision/latest/scale-to-width-down/800?cb=20250531030124",
            "https://static.wikia.nocookie.net/projectsekai/images/d/dd/Intersecting_Worlds.png/revision/latest/scale-to-width-down/800?cb=20260509191513",
            "https://static.wikia.nocookie.net/projectsekai/images/a/af/Wrapped_Up_In_Your_Emotions_T.png/revision/latest/scale-to-width-down/800?cb=20250330081518",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2b/From_The_Window_SEKAI_T.png/revision/latest/scale-to-width-down/800?cb=20250208154914",
            "https://static.wikia.nocookie.net/projectsekai/images/1/19/Let%27s_Enjoy_The_Movie%21_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20250117204930",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3e/Entrusted_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20240817030045",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Beyond_That_Door_T.png/revision/latest/scale-to-width-down/800?cb=20240630030245",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1b/Marks_With_A_Message_T.png/revision/latest/scale-to-width-down/800?cb=20240220051141",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a9/Featuring_Hello_Kitty_T.png/revision/latest/scale-to-width-down/800?cb=20231205054425",
            "https://static.wikia.nocookie.net/projectsekai/images/3/32/By_The_Lakeside.png/revision/latest/scale-to-width-down/800?cb=20231111125648",
            "https://static.wikia.nocookie.net/projectsekai/images/7/73/Brand_New_Empty_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20230930031417",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a4/Brand_New_Wonderland_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20230930031417",
            "https://static.wikia.nocookie.net/projectsekai/images/d/de/Brand_New_Street_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20230930031417",
            "https://static.wikia.nocookie.net/projectsekai/images/0/04/Brand_New_Stage_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20230930031417",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2e/Brand_New_School_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20230930031417",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a5/Original_Style_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20230930030728",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bc/Shiny_Smiley_Magic_T.png/revision/latest/scale-to-width-down/800?cb=20230831044705",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c1/Because_You_Burn_So_Bright.png/revision/latest/scale-to-width-down/800?cb=20230810101218",
            "https://static.wikia.nocookie.net/projectsekai/images/6/68/Yokohama%3F_I_Predict_Good_Food%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20230511100010",
            "https://static.wikia.nocookie.net/projectsekai/images/1/16/Intro_To_Street_Music_T.png/revision/latest/scale-to-width-down/800?cb=20230330050940",
            "https://static.wikia.nocookie.net/projectsekai/images/1/13/Good_At_Cooking%3F_T.png/revision/latest/scale-to-width-down/800?cb=20230228115121",
            "https://static.wikia.nocookie.net/projectsekai/images/7/74/Watchful_Seniors_T.png/revision/latest/scale-to-width-down/800?cb=20230121080734",
            "https://static.wikia.nocookie.net/projectsekai/images/4/40/Voices_In_Unison_T.png/revision/latest/scale-to-width-down/800?cb=20221111031404",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e7/Feeling_Down%2C_Down%2C_Down_T.png/revision/latest/scale-to-width-down/800?cb=20221021071416",
            "https://static.wikia.nocookie.net/projectsekai/images/3/31/At_Least_Let_Me_T.png/revision/latest/scale-to-width-down/800?cb=20220930030401",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f8/Miku_Miku_%E2%98%86_Gunner%21.png/revision/latest/scale-to-width-down/800?cb=20220731002455",
            "https://static.wikia.nocookie.net/projectsekai/images/6/68/How_About_Tickling%3F_T.png/revision/latest/scale-to-width-down/800?cb=20220430142651",
            "https://static.wikia.nocookie.net/projectsekai/images/5/51/Become_The_Understudy%21.png/revision/latest/scale-to-width-down/800?cb=20220411142156",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9f/Among_The_Petals_Dancing_In_The_Wind_T.png/revision/latest/scale-to-width-down/800?cb=20220330144412",
            "https://static.wikia.nocookie.net/projectsekai/images/1/11/The_SEKAI_Dressing_Room_Is_This_Way%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20220714204439",
            "https://static.wikia.nocookie.net/projectsekai/images/5/50/Watching_Over_Those_First_Feelings.png/revision/latest/scale-to-width-down/800?cb=20220121191235",
            "https://static.wikia.nocookie.net/projectsekai/images/1/13/The_Top_Karuta-Playing_Idol%3F_T.png/revision/latest/scale-to-width-down/800?cb=20211231153612",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3d/The_Slothful%2C_Sleepless_Widow.png/revision/latest/scale-to-width-down/800?cb=20211213073313",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b5/Straightforward_Lyrics_T.png/revision/latest/scale-to-width-down/800?cb=20211130074332",
            "https://static.wikia.nocookie.net/projectsekai/images/7/78/Even_What_You_Don%27t_Want_To_Hear_T.png/revision/latest/scale-to-width-down/800?cb=20211011083136",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5d/Where_Feelings_Come_Together_T.png/revision/latest/scale-to-width-down/800?cb=20211001234441",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8b/Rooftop_Chat_T.png/revision/latest/scale-to-width-down/800?cb=20210831124731",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Where_Could_The_Big_Shell_Be%3F_T.png/revision/latest/scale-to-width-down/800?cb=20210731071227",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e4/An_Evolving_Tone_T.png/revision/latest/scale-to-width-down/800?cb=20210403032010",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1c/Powerful_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20220714202344",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ec/Wonder%E2%98%86Christmas%21_T.png/revision/latest/scale-to-width-down/800?cb=20201218101332",
            "https://static.wikia.nocookie.net/projectsekai/images/8/88/Time_To_Cheer%21_T.png/revision/latest/scale-to-width-down/800?cb=20201109065043",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ac/Severed_Thread_T.png/revision/latest/scale-to-width-down/800?cb=20201028111232",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d3/The_Big_Debut_T.png/revision/latest/scale-to-width-down/800?cb=20220522150024",
            "https://static.wikia.nocookie.net/projectsekai/images/0/01/Protective_Gaze_T.png/revision/latest/scale-to-width-down/800?cb=20220522162859",
            "https://static.wikia.nocookie.net/projectsekai/images/3/32/Empty_SEKAI_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20220522153941",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3e/Wonderland_SEKAI_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20220522153927",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d9/Street_SEKAI_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20220522153841",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0b/Stage_SEKAI_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20220522153823",
            "https://static.wikia.nocookie.net/projectsekai/images/9/96/School_SEKAI_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20220522153739",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4f/Legendary_Songstress.png/revision/latest/scale-to-width-down/800?cb=20231021140242",
        ];
        const MIKU_CAPTIONS: &[&str] = &[
            "🎂 Happy Anniversary!! 2026",
            "🎂 Happy Anniversary!! 2025",
            "🎂 Happy Anniversary!! 2024",
            "🎂 Happy Anniversary!! 2023",
            "🎂 Happy Anniversary!!",
            "⭐⭐⭐⭐ A Future We Can Walk Toward Together",
            "⭐⭐ First Class Meeting In A While",
            "⭐⭐⭐⭐ That Glint In Your Eye",
            "⭐⭐⭐⭐ A Close Interview With Miku!",
            "⭐⭐⭐⭐ The Joy Of Being Able To Help",
            "⭐⭐⭐⭐ Favorite Clothes",
            "⭐⭐⭐ Repayment In Ice Cream",
            "⭐⭐ Time For A Break",
            "⭐⭐⭐⭐ A Guiding Song",
            "⭐⭐⭐⭐ A Precious Promise",
            "⭐⭐⭐ So Hoppy To See You!",
            "⭐⭐⭐⭐ An Imminent Threat",
            "⭐⭐⭐⭐ Intersecting Worlds",
            "⭐⭐⭐⭐ Wrapped Up In Your Emotions",
            "⭐⭐⭐⭐ From The Window SEKAI",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ Entrusted Feelings",
            "⭐⭐⭐⭐ Beyond That Door",
            "⭐⭐⭐⭐ Marks With A Message",
            "⭐⭐⭐⭐ Featuring Hello Kitty",
            "⭐⭐ By The Lakeside",
            "⭐⭐ Brand New Empty",
            "⭐⭐ Brand New Wonderland",
            "⭐⭐ Brand New Street",
            "⭐⭐ Brand New Stage",
            "⭐⭐ Brand New School",
            "⭐⭐ Original Style",
            "⭐⭐⭐⭐ Shiny Smiley Magic",
            "⭐⭐ Because You Burn So Bright",
            "⭐⭐⭐⭐ Yokohama? I Predict Good Food♪",
            "⭐⭐⭐⭐ Intro To Street Music",
            "⭐⭐⭐ Good At Cooking?",
            "⭐⭐⭐ Watchful Seniors",
            "⭐⭐⭐⭐ Voices In Unison",
            "⭐⭐⭐ Feeling Down, Down, Down",
            "⭐⭐⭐⭐ At Least Let Me",
            "⭐⭐ Miku Miku ☆ Gunner!",
            "⭐⭐⭐ How About Tickling?",
            "⭐⭐ Become The Understudy!",
            "⭐⭐⭐⭐ Among The Petals Dancing In The Wind",
            "⭐⭐⭐⭐ The SEKAI Dressing Room Is This Way♪",
            "⭐⭐ Watching Over Those First Feelings",
            "⭐⭐⭐ The Top Karuta-Playing Idol?",
            "⭐⭐ The Slothful, Sleepless Widow",
            "⭐⭐⭐⭐ Straightforward Lyrics",
            "⭐⭐⭐⭐ Even What You Don't Want To Hear",
            "⭐⭐⭐⭐ Where Feelings Come Together",
            "⭐⭐⭐ Rooftop Chat",
            "⭐⭐⭐ Where Could The Big Shell Be?",
            "⭐⭐⭐⭐ An Evolving Tone",
            "⭐⭐⭐⭐ Powerful Smile",
            "⭐⭐⭐⭐ Wonder☆Christmas!",
            "⭐⭐⭐⭐ Time To Cheer!",
            "⭐⭐⭐⭐ Severed Thread",
            "⭐⭐⭐⭐ The Big Debut",
            "⭐⭐⭐ Protective Gaze",
            "⭐⭐ Empty SEKAI",
            "⭐⭐ Wonderland SEKAI",
            "⭐⭐ Street SEKAI",
            "⭐⭐ Stage SEKAI",
            "⭐⭐ School SEKAI",
            "⭐ Legendary Songstress",
        ];
        const LUKA_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/f/f2/Happy_Anniversary%21%21_2026_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20260125175651",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ed/Happy_Anniversary%21%21_2025_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20250129150033",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a1/Happy_Anniversary%21%21_2024_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20240129150532",
            "https://static.wikia.nocookie.net/projectsekai/images/3/33/Happy_Anniversary%21%21_2023_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20230129160307",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c7/Happy_Anniversary%21%21_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20220129151359",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f5/To_Break_The_Lock_T.png/revision/latest/scale-to-width-down/800?cb=20261031030026",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2a/A_Quiet_Prayer_T.png/revision/latest/scale-to-width-down/800?cb=20260914033814",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3f/Yay%2C_We%27re_Getting_Along%21_T.png/revision/latest/scale-to-width-down/800?cb=20260829063730",
            "https://static.wikia.nocookie.net/projectsekai/images/4/46/An_Entrusted_Wish_T.png/revision/latest/scale-to-width-down/800?cb=20260608032146",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d3/The_Feeling_Of_Cheering_You_On_Is_The_Best%21_T.png/revision/latest/scale-to-width-down/800?cb=20260409030317",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f2/The_Best_Practice_Partner_T.png/revision/latest/scale-to-width-down/800?cb=20260210030032",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6a/Amusement_Foreseen_T.png/revision/latest/scale-to-width-down/800?cb=20251210030046",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3c/With_You_While_You_Doubt_T.png/revision/latest/scale-to-width-down/800?cb=20251130060026",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cc/An_Exhilarating_Stage%21_T.png/revision/latest/scale-to-width-down/800?cb=20250906030332",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fc/Between_You_And_Me_T.png/revision/latest/scale-to-width-down/800?cb=20250731030102",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a1/Gentle_Wake-Up_Call_T.png/revision/latest/scale-to-width-down/800?cb=20250707060008",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6c/Feelings_From_Each_SEKAI_T.png/revision/latest/scale-to-width-down/800?cb=20250330080939",
            "https://static.wikia.nocookie.net/projectsekai/images/6/65/Accept_Your_Regrets_T.png/revision/latest/scale-to-width-down/800?cb=20250210030026",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0c/Let%27s_Enjoy_The_Movie%21_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20250117204914",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Making_Lanterns_Looks_Fun%21_T.png/revision/latest/scale-to-width-down/800?cb=20241221030148",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8b/Their_Music_Video_T.png/revision/latest/scale-to-width-down/800?cb=20241031080918",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e9/Being_There_T.png/revision/latest/scale-to-width-down/800?cb=20240817030217",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4c/Starting_Point.png/revision/latest/scale-to-width-down/800?cb=20240717114032",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ac/From_The_Watchtower_T.png/revision/latest/scale-to-width-down/800?cb=20240709030458",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ad/Fluffy_Dream_Wedding_T.png/revision/latest/scale-to-width-down/800?cb=20240531050710",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b1/Lay_Your_Feelings_Bare_T.png/revision/latest/scale-to-width-down/800?cb=20240430091354",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b0/Photo_Contest_in_SEKAI%21.png/revision/latest/scale-to-width-down/800?cb=20240131111225",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f5/Greetings_Are_Idol_101_T.png/revision/latest/scale-to-width-down/800?cb=20231210043929",
            "https://static.wikia.nocookie.net/projectsekai/images/4/44/Featuring_MY_SWEET_PIANO.png/revision/latest/scale-to-width-down/800?cb=20231205044749",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4e/Surprise_Challenger_T.png/revision/latest/scale-to-width-down/800?cb=20231012085748",
            "https://static.wikia.nocookie.net/projectsekai/images/8/86/Brand_New_School_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20230930031417",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b5/Original_Style_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20230930030728",
            "https://static.wikia.nocookie.net/projectsekai/images/3/32/Sharing_My_Shine_T.png/revision/latest/scale-to-width-down/800?cb=20230831044659",
            "https://static.wikia.nocookie.net/projectsekai/images/3/30/Growing_Unease.png/revision/latest/scale-to-width-down/800?cb=20230711070926",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7f/Take_A_New_Angle_T.png/revision/latest/scale-to-width-down/800?cb=20230430030023",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5c/Resonating_Roughly_But_Richly.png/revision/latest/scale-to-width-down/800?cb=20230219064953",
            "https://static.wikia.nocookie.net/projectsekai/images/4/47/Hurry_To_Your_Teammate%21_T.png/revision/latest/scale-to-width-down/800?cb=20221211030020",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1f/Recounting_To_Your_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20220930030530",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d8/Choosing_To_Wait.png/revision/latest/scale-to-width-down/800?cb=20220820060659",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1b/Support_Under_The_Blazing_Sun_T.png/revision/latest/scale-to-width-down/800?cb=20220630085946",
            "https://static.wikia.nocookie.net/projectsekai/images/2/28/What_Do_Kappas_Like%3F_T.png/revision/latest/scale-to-width-down/800?cb=20220510030630",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5e/Precise_Advice.png/revision/latest/scale-to-width-down/800?cb=20220421141824",
            "https://static.wikia.nocookie.net/projectsekai/images/a/aa/Chalkboard_Cherry_Blossoms_In_Bloom_T.png/revision/latest/scale-to-width-down/800?cb=20220330144713",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b9/Here_Comes_The_Free_Spirit%21_T.png/revision/latest/scale-to-width-down/800?cb=20211220151809",
            "https://static.wikia.nocookie.net/projectsekai/images/d/db/The_Madly_Envious_Tailor_T.png/revision/latest/scale-to-width-down/800?cb=20211213065650",
            "https://static.wikia.nocookie.net/projectsekai/images/8/85/Reassuring_Words_T.png/revision/latest/scale-to-width-down/800?cb=20211120061812",
            "https://static.wikia.nocookie.net/projectsekai/images/0/08/Longing_For_The_Sea_T.png/revision/latest/scale-to-width-down/800?cb=20210820071315",
            "https://static.wikia.nocookie.net/projectsekai/images/3/38/Doing_Things_My_Own_Way_T.png/revision/latest/scale-to-width-down/800?cb=20210621063211",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Fairy_Lantern%E2%99%AA.png/revision/latest/scale-to-width-down/800?cb=20210510060809",
            "https://static.wikia.nocookie.net/projectsekai/images/1/15/An_Idol%27s_Knowledge_T.png/revision/latest/scale-to-width-down/800?cb=20210322060537",
            "https://static.wikia.nocookie.net/projectsekai/images/6/63/A_Happy_Doll_Festival%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20210310055814",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/A_New_Member_Arrives%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20210121095447",
            "https://static.wikia.nocookie.net/projectsekai/images/8/85/Elegant_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20220714202636",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bf/Wiping_Away_Twilight_Rain_T.png/revision/latest/scale-to-width-down/800?cb=20201117165311",
            "https://static.wikia.nocookie.net/projectsekai/images/8/85/Guiding_Hand_T.png/revision/latest/scale-to-width-down/800?cb=20220522163124",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f4/School_SEKAI_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20220522154115",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Cool_Beauty.png/revision/latest/scale-to-width-down/800?cb=20230807095736",
        ];
        const LUKA_CAPTIONS: &[&str] = &[
            "🎂 Happy Anniversary!! 2026",
            "🎂 Happy Anniversary!! 2025",
            "🎂 Happy Anniversary!! 2024",
            "🎂 Happy Anniversary!! 2023",
            "🎂 Happy Anniversary!!",
            "⭐⭐⭐⭐ To Break The Lock",
            "⭐⭐⭐⭐ A Quiet Prayer",
            "⭐⭐⭐⭐ Yay, We're Getting Along!",
            "⭐⭐⭐⭐ An Entrusted Wish",
            "⭐⭐⭐⭐ The Feeling Of Cheering You On Is The Best!",
            "⭐⭐⭐⭐ The Best Practice Partner",
            "⭐⭐⭐⭐ Amusement Foreseen",
            "⭐⭐⭐ With You While You Doubt",
            "⭐⭐⭐⭐ An Exhilarating Stage!",
            "⭐⭐⭐⭐ Between You And Me",
            "⭐⭐⭐ Gentle Wake-Up Call",
            "⭐⭐⭐⭐ Feelings From Each SEKAI",
            "⭐⭐⭐⭐ Accept Your Regrets",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ Making Lanterns Looks Fun!",
            "⭐⭐⭐ Their Music Video",
            "⭐⭐⭐⭐ Being There",
            "⭐⭐ Starting Point",
            "⭐⭐⭐⭐ From The Watchtower",
            "⭐⭐⭐⭐ Fluffy Dream Wedding",
            "⭐⭐⭐ Lay Your Feelings Bare",
            "⭐⭐ Photo Contest in SEKAI!",
            "⭐⭐⭐⭐ Greetings Are Idol 101",
            "⭐⭐ Featuring MY SWEET PIANO",
            "⭐⭐⭐⭐ Surprise Challenger",
            "⭐⭐ Brand New School",
            "⭐⭐ Original Style",
            "⭐⭐⭐⭐ Sharing My Shine",
            "⭐⭐ Growing Unease",
            "⭐⭐⭐⭐ Take A New Angle",
            "⭐⭐ Resonating Roughly But Richly",
            "⭐⭐⭐⭐ Hurry To Your Teammate!",
            "⭐⭐⭐⭐ Recounting To Your Feelings",
            "⭐⭐ Choosing To Wait",
            "⭐⭐⭐ Support Under The Blazing Sun",
            "⭐⭐⭐⭐ What Do Kappas Like?",
            "⭐⭐ Precise Advice",
            "⭐⭐⭐⭐ Chalkboard Cherry Blossoms In Bloom",
            "⭐⭐⭐ Here Comes The Free Spirit!",
            "⭐⭐⭐⭐ The Madly Envious Tailor",
            "⭐⭐⭐⭐ Reassuring Words",
            "⭐⭐⭐⭐ Longing For The Sea",
            "⭐⭐⭐⭐ Doing Things My Own Way",
            "⭐⭐ Fairy Lantern♪",
            "⭐⭐⭐ An Idol's Knowledge",
            "⭐⭐⭐ A Happy Doll Festival♪",
            "⭐⭐⭐⭐ A New Member Arrives♪",
            "⭐⭐⭐⭐ Elegant Smile",
            "⭐⭐⭐⭐ Wiping Away Twilight Rain",
            "⭐⭐⭐ Guiding Hand",
            "⭐⭐ School SEKAI",
            "⭐ Cool Beauty",
        ];
        const MEIKO_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/1/17/Happy_Anniversary%21%21_2026_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20261031150118",
            "https://static.wikia.nocookie.net/projectsekai/images/c/ca/Happy_Anniversary%21%21_2025_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20251101183643",
            "https://static.wikia.nocookie.net/projectsekai/images/d/df/Happy_Anniversary%21%21_2024_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20241104150013",
            "https://static.wikia.nocookie.net/projectsekai/images/2/24/Happy_Anniversary%21%21_2023_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20231104163658",
            "https://static.wikia.nocookie.net/projectsekai/images/b/be/Happy_Anniversary%21%21_2022_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20221104192011",
            "https://static.wikia.nocookie.net/projectsekai/images/7/75/Happy_Anniversary%21%21_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20211104234945",
            "https://static.wikia.nocookie.net/projectsekai/images/8/82/Advice_From_Your_Senior_T.png/revision/latest/scale-to-width-down/800?cb=20261012030022",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9c/Yoidore_Shirazu_%28Card%29.png/revision/latest/scale-to-width-down/800?cb=20260903060733",
            "https://static.wikia.nocookie.net/projectsekai/images/6/68/Should_We_Politely_Split_Into_Teams%3F.png/revision/latest/scale-to-width-down/800?cb=20260829070017",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d7/Between_The_Waves_T.png/revision/latest/scale-to-width-down/800?cb=20260817032503",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a9/A_Calm_Evening_T.png/revision/latest/scale-to-width-down/800?cb=20260709030058",
            "https://static.wikia.nocookie.net/projectsekai/images/2/22/The_Great_Detective_MEIKO%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20260330032626",
            "https://static.wikia.nocookie.net/projectsekai/images/5/59/What_Needs_Protection%2C_What_Has_Shaken_T.png/revision/latest/scale-to-width-down/800?cb=20260111030034",
            "https://static.wikia.nocookie.net/projectsekai/images/1/10/A_Special_Cheer%21_T.png/revision/latest/scale-to-width-down/800?cb=20251021031003",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f7/Sensing_A_Depth_Of_Feeling_T.png/revision/latest/scale-to-width-down/800?cb=20251011060023",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4d/Featuring_Ichigotchi.png/revision/latest/scale-to-width-down/800?cb=20250919044044",
            "https://static.wikia.nocookie.net/projectsekai/images/6/67/Feasting_Like_A_Queen%21_T.png/revision/latest/scale-to-width-down/800?cb=20250906030333",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c6/Heat%27s_My_Game.png/revision/latest/scale-to-width-down/800?cb=20250715060158",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7f/MORE_MORE_Training%21_T.png/revision/latest/scale-to-width-down/800?cb=20250523030240",
            "https://static.wikia.nocookie.net/projectsekai/images/1/10/A_Clever_Idea.png/revision/latest/scale-to-width-down/800?cb=20250228060029",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/Wink%2C_I_Was_Never_Here%21_T.png/revision/latest/scale-to-width-down/800?cb=20250220030346",
            "https://static.wikia.nocookie.net/projectsekai/images/d/dd/Let%27s_Enjoy_The_Movie%21_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20250117204914",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a1/What_I_Need_To_Do_T.png/revision/latest/scale-to-width-down/800?cb=20241130030629",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a6/Training_For_A_Dream%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20240910061059",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0e/With_A_Soothing_Fragrance_T.png/revision/latest/scale-to-width-down/800?cb=20240817030253",
            "https://static.wikia.nocookie.net/projectsekai/images/5/52/Feeling_What_My_Selves_Feel_T.png/revision/latest/scale-to-width-down/800?cb=20240630030048",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7c/Who_We_Are_T.png/revision/latest/scale-to-width-down/800?cb=20240420033554",
            "https://static.wikia.nocookie.net/projectsekai/images/1/18/Because_They%27re_Important_T.png/revision/latest/scale-to-width-down/800?cb=20240322085445",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6a/The_Same_Excitement.png/revision/latest/scale-to-width-down/800?cb=20240109120457",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ef/Teach_Us%2C_Ms._Shiho%21_T.png/revision/latest/scale-to-width-down/800?cb=20240102193538",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Featuring_nya%E3%83%BBni%E3%83%BBnyu%E3%83%BBnye%E3%83%BBnyon.png/revision/latest/scale-to-width-down/800?cb=20231205050402",
            "https://static.wikia.nocookie.net/projectsekai/images/3/35/Freewheeler_With_A_Three-Wheeler_T.png/revision/latest/scale-to-width-down/800?cb=20231122092838",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c7/A_Name_Held_Dear_T.png/revision/latest/scale-to-width-down/800?cb=20230930062309",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1d/Brand_New_Street_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20230930031416",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4d/Original_Style_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20230930030728",
            "https://static.wikia.nocookie.net/projectsekai/images/4/43/Even_Just_A_Little_T.png/revision/latest/scale-to-width-down/800?cb=20230831061758",
            "https://static.wikia.nocookie.net/projectsekai/images/3/39/Narrator_Of_Happiness_T.png/revision/latest/scale-to-width-down/800?cb=20230821030015",
            "https://static.wikia.nocookie.net/projectsekai/images/3/32/Dependable_Warmth_T.png/revision/latest/scale-to-width-down/800?cb=20230411030011",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6d/Strength_From_Kindness.png/revision/latest/scale-to-width-down/800?cb=20230311065910",
            "https://static.wikia.nocookie.net/projectsekai/images/0/05/To_Be_More_And_More_Supportive.png/revision/latest/scale-to-width-down/800?cb=20230210082630",
            "https://static.wikia.nocookie.net/projectsekai/images/8/84/As_A_Fan_T.png/revision/latest/scale-to-width-down/800?cb=20221130030007",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f7/Let%27s_Start_With_Some_Sit-Ups_T.png/revision/latest/scale-to-width-down/800?cb=20220810030244",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e9/A_Challenging_Spirit%21_T.png/revision/latest/scale-to-width-down/800?cb=20220620071031",
            "https://static.wikia.nocookie.net/projectsekai/images/d/de/For_All_Your_Hard_Work_T.png/revision/latest/scale-to-width-down/800?cb=20220531030850",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7c/Spring_Menu_Tasting_T.png/revision/latest/scale-to-width-down/800?cb=20220330144036",
            "https://static.wikia.nocookie.net/projectsekai/images/2/22/Where_Is_The_Crying_Coming_From%3F_T.png/revision/latest/scale-to-width-down/800?cb=20230113022648",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4b/The_Evil_Food_Eater_T.png/revision/latest/scale-to-width-down/800?cb=20211213070609",
            "https://static.wikia.nocookie.net/projectsekai/images/2/27/The_Scales_Of_Justice_T.png/revision/latest/scale-to-width-down/800?cb=20211031112352",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bb/Use_A_Rabbit_As_A_Springboard%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20210831124956",
            "https://static.wikia.nocookie.net/projectsekai/images/8/88/Talking_Coffee_Time_T.png/revision/latest/scale-to-width-down/800?cb=20210709090324",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6c/A_New_Face_Who_Looks_Good_In_Red%21_T.png/revision/latest/scale-to-width-down/800?cb=20210521060813",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b1/Looking_For_Answers.png/revision/latest/scale-to-width-down/800?cb=20210421115400",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Necessary_Distance_T.png/revision/latest/scale-to-width-down/800?cb=20210411060027",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bb/Third_Senpai_T.png/revision/latest/scale-to-width-down/800?cb=20210110045857",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0d/Tell_Me_About_Your_Christmas%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20201218101125",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b0/Warm_Gaze.png/revision/latest/scale-to-width-down/800?cb=20201130055809",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5d/A_Quality_Blend_T.png/revision/latest/scale-to-width-down/800?cb=20220522163401",
            "https://static.wikia.nocookie.net/projectsekai/images/2/24/Street_SEKAI_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20220522154216",
            "https://static.wikia.nocookie.net/projectsekai/images/a/aa/Red_Melody.png/revision/latest/scale-to-width-down/800?cb=20230807095747",
        ];
        const MEIKO_CAPTIONS: &[&str] = &[
            "🎂 Happy Anniversary!! 2026",
            "🎂 Happy Anniversary!! 2025",
            "🎂 Happy Anniversary!! 2024",
            "🎂 Happy Anniversary!! 2023",
            "🎂 Happy Anniversary!! 2022",
            "🎂 Happy Anniversary!!",
            "⭐⭐⭐⭐ Advice From Your Senior",
            "⭐⭐⭐⭐ Yoidore Shirazu",
            "⭐⭐ Should We Politely Split Into Teams?",
            "⭐⭐⭐⭐ Between The Waves",
            "⭐⭐⭐⭐ A Calm Evening",
            "⭐⭐⭐⭐ The Great Detective MEIKO?!",
            "⭐⭐⭐⭐ What Needs Protection, What Has Shaken",
            "⭐⭐⭐⭐ A Special Cheer!",
            "⭐⭐⭐ Sensing A Depth Of Feeling",
            "⭐⭐ Featuring Ichigotchi",
            "⭐⭐⭐⭐ Feasting Like A Queen!",
            "⭐⭐ Heat's My Game",
            "⭐⭐⭐⭐ MORE MORE Training!",
            "⭐⭐ A Clever Idea",
            "⭐⭐⭐⭐ Wink, I Was Never Here!",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ What I Need To Do",
            "⭐⭐⭐ Training For A Dream♪",
            "⭐⭐⭐⭐ With A Soothing Fragrance",
            "⭐⭐⭐⭐ Feeling What My Selves Feel",
            "⭐⭐⭐⭐ Who We Are",
            "⭐⭐⭐⭐ Because They're Important",
            "⭐⭐ The Same Excitement",
            "⭐⭐⭐⭐ Teach Us, Ms. Shiho!",
            "⭐⭐ Featuring nya・ni・nyu・nye・nyon",
            "⭐⭐⭐⭐ Freewheeler With A Three-Wheeler",
            "⭐⭐⭐⭐ A Name Held Dear",
            "⭐⭐ Brand New Street",
            "⭐⭐ Original Style",
            "⭐⭐⭐ Even Just A Little",
            "⭐⭐⭐⭐ Narrator Of Happiness",
            "⭐⭐⭐⭐ Dependable Warmth",
            "⭐⭐ Strength From Kindness",
            "⭐⭐ To Be More And More Supportive",
            "⭐⭐⭐⭐ As A Fan",
            "⭐⭐⭐⭐ Let's Start With Some Sit-Ups",
            "⭐⭐⭐ A Challenging Spirit!",
            "⭐⭐⭐⭐ For All Your Hard Work",
            "⭐⭐⭐ Spring Menu Tasting",
            "⭐⭐⭐⭐ Where Is The Crying Coming From?",
            "⭐⭐⭐⭐ The Evil Food Eater",
            "⭐⭐⭐ The Scales Of Justice",
            "⭐⭐⭐⭐ Use A Rabbit As A Springboard?!",
            "⭐⭐⭐⭐ Talking Coffee Time",
            "⭐⭐⭐ A New Face Who Looks Good In Red!",
            "⭐⭐ Looking For Answers",
            "⭐⭐⭐⭐ Necessary Distance",
            "⭐⭐⭐⭐ Third Senpai",
            "⭐⭐⭐⭐ Tell Me About Your Christmas♪",
            "⭐⭐ Warm Gaze",
            "⭐⭐⭐ A Quality Blend",
            "⭐⭐ Street SEKAI",
            "⭐ Red Melody",
        ];
        const RIN_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/f/f1/Happy_Anniversary%21%21_2025_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20251222152600",
            "https://static.wikia.nocookie.net/projectsekai/images/0/09/Happy_Anniversary%21%21_2024_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20241226150134",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5f/Happy_Anniversary%21%21_2023_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20231226171355",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2b/Happy_Anniversary%21%21_2022_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20221226161601",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6e/Happy_Anniversary%21%21_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20211227221523",
            "https://static.wikia.nocookie.net/projectsekai/images/9/99/A_Sigh_Of_Relief_T.png/revision/latest/scale-to-width-down/800?cb=20261130061625",
            "https://static.wikia.nocookie.net/projectsekai/images/e/eb/Beyond_That_Glittering_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20261111041616",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Feelings_And_Singing_Voices_Overlapping_T.png/revision/latest/scale-to-width-down/800?cb=20260906031412",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3b/Decorating_The_Place_With_Balloons%E2%99%AA.png/revision/latest/scale-to-width-down/800?cb=20260829065514",
            "https://static.wikia.nocookie.net/projectsekai/images/b/be/Too_Much_To_Do%21%3F_T.png/revision/latest/scale-to-width-down/800?cb=20260731052622",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4a/Imitating_Dancing%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20260517031228",
            "https://static.wikia.nocookie.net/projectsekai/images/a/af/Rin_Wants_To_Tag_Along%21_T.png/revision/latest/scale-to-width-down/800?cb=20260219041918",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cc/Cheering_For_Those_Working_Hard_T.png/revision/latest/scale-to-width-down/800?cb=20251231030121",
            "https://static.wikia.nocookie.net/projectsekai/images/0/06/A_Little_Guardian_T.png/revision/latest/scale-to-width-down/800?cb=20251110030035",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9d/Merry-Go-Round_Merriment%21_T.png/revision/latest/scale-to-width-down/800?cb=20250906030322",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0c/Bringing_The_Fun_And_Games%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20250715030349",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0b/A_Reassuring_Spell.png/revision/latest/scale-to-width-down/800?cb=20250330081409",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8d/Unheard_Voice_T.png/revision/latest/scale-to-width-down/800?cb=20250320060016",
            "https://static.wikia.nocookie.net/projectsekai/images/5/52/No_Head_Pats%2C_Thank_You%21_T.png/revision/latest/scale-to-width-down/800?cb=20250228030043",
            "https://static.wikia.nocookie.net/projectsekai/images/9/96/Dressing_Up_Is_Hard_T.png/revision/latest/scale-to-width-down/800?cb=20250121030257",
            "https://static.wikia.nocookie.net/projectsekai/images/8/83/Let%27s_Enjoy_The_Movie%21_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20250117204914",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e9/A_Dreamy_Mountain_Of_Grapes_T.png/revision/latest/scale-to-width-down/800?cb=20241110030621",
            "https://static.wikia.nocookie.net/projectsekai/images/b/be/Unfamiliar_Versions_Of_Me_T.png/revision/latest/scale-to-width-down/800?cb=20240930030926",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e0/Cheering_Front_And_Center%21_T.png/revision/latest/scale-to-width-down/800?cb=20240817030116",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2e/Adding_My_Message%21_T.png/revision/latest/scale-to-width-down/800?cb=20240731064943",
            "https://static.wikia.nocookie.net/projectsekai/images/2/24/First_Thunder_T.png/revision/latest/scale-to-width-down/800?cb=20240620042052",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0a/Mystery_Path_Discovered%3F%21.png/revision/latest/scale-to-width-down/800?cb=20240509131120",
            "https://static.wikia.nocookie.net/projectsekai/images/7/72/Lit_By_The_Screen_T.png/revision/latest/scale-to-width-down/800?cb=20240123050212",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7e/Coloring_SEKAI.png/revision/latest/scale-to-width-down/800?cb=20231220071451",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b0/Featuring_Little_Twin_Stars_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20231205044559",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c2/Share_Your_Memories_T.png/revision/latest/scale-to-width-down/800?cb=20231022071905",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4f/Brand_New_Stage_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20230930031416",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fa/Original_Style_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20230930030728",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e2/Another_Me_T.png/revision/latest/scale-to-width-down/800?cb=20230831044703",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e7/Leave_It_To_Us%21_T.png/revision/latest/scale-to-width-down/800?cb=20230610030024",
            "https://static.wikia.nocookie.net/projectsekai/images/9/90/Mission_Accomplished%21_High_Five%21_T.png/revision/latest/scale-to-width-down/800?cb=20230531125512",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1e/A_Bridge_To_Mend_Your_Bond_T.png/revision/latest/scale-to-width-down/800?cb=20230330043713",
            "https://static.wikia.nocookie.net/projectsekai/images/f/ff/Playing_Tag_With_Lion_Dance_Robot_T.png/revision/latest/scale-to-width-down/800?cb=20221231030033",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4b/Let%27s_Enjoy_The_School_Festival%E2%99%AA.png/revision/latest/scale-to-width-down/800?cb=20221031062713",
            "https://static.wikia.nocookie.net/projectsekai/images/7/75/Unspeakable_Words_T.png/revision/latest/scale-to-width-down/800?cb=20220831082621",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Be_Quiet_During_The_Movie%21_T.png/revision/latest/scale-to-width-down/800?cb=20220711052144",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f9/You_Can_Rely_On_Me_More%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20220430031859",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8e/Bloomy_Idol%E2%99%AA.png/revision/latest/scale-to-width-down/800?cb=20220330143924",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fa/Sending_My_Singing_Voice_T.png/revision/latest/scale-to-width-down/800?cb=20220320070948",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1f/Idol_On_Cake%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20220131151908",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e0/The_Arrogant_Princess_T.png/revision/latest/scale-to-width-down/800?cb=20211213064909",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9b/Intelligent_City_Girl.png/revision/latest/scale-to-width-down/800?cb=20211021063047",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2c/The_Girl_From_The_Album_T.png/revision/latest/scale-to-width-down/800?cb=20210922234755",
            "https://static.wikia.nocookie.net/projectsekai/images/d/da/Pop_Out_SEKAI.png/revision/latest/scale-to-width-down/800?cb=20210709091647",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c9/A_Tomboyish_Melody_T.png/revision/latest/scale-to-width-down/800?cb=20210630105458",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5d/Smile_Night_Time%21_T.png/revision/latest/scale-to-width-down/800?cb=20220522171134",
            "https://static.wikia.nocookie.net/projectsekai/images/2/21/The_Reason_We_Met_T.png/revision/latest/scale-to-width-down/800?cb=20210218063101",
            "https://static.wikia.nocookie.net/projectsekai/images/8/84/Cupid_Of_Friendship_T.png/revision/latest/scale-to-width-down/800?cb=20210208091918",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bf/All_To_See_You_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20201118104324",
            "https://static.wikia.nocookie.net/projectsekai/images/3/38/Heated_Argument_T.png/revision/latest/scale-to-width-down/800?cb=20220522150356",
            "https://static.wikia.nocookie.net/projectsekai/images/9/98/Sparkling_Performance_T.png/revision/latest/scale-to-width-down/800?cb=20220522162944",
            "https://static.wikia.nocookie.net/projectsekai/images/2/21/Stage_SEKAI_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20220522153955",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6e/Bursting_With_Energy%21.png/revision/latest/scale-to-width-down/800?cb=20230807092154",
        ];
        const RIN_CAPTIONS: &[&str] = &[
            "🎂 Happy Anniversary!! 2025",
            "🎂 Happy Anniversary!! 2024",
            "🎂 Happy Anniversary!! 2023",
            "🎂 Happy Anniversary!! 2022",
            "🎂 Happy Anniversary!!",
            "⭐⭐⭐ A Sigh Of Relief",
            "⭐⭐⭐⭐ Beyond That Glittering Smile",
            "⭐⭐⭐⭐ Feelings And Singing Voices Overlapping",
            "⭐⭐ Decorating The Place With Balloons♪",
            "⭐⭐⭐⭐ Too Much To Do!?",
            "⭐⭐⭐⭐ Imitating Dancing♪",
            "⭐⭐⭐⭐ Rin Wants To Tag Along!",
            "⭐⭐⭐⭐ Cheering For Those Working Hard",
            "⭐⭐⭐⭐ A Little Guardian",
            "⭐⭐⭐⭐ Merry-Go-Round Merriment!",
            "⭐⭐⭐⭐ Bringing The Fun And Games♪",
            "⭐⭐ A Reassuring Spell",
            "⭐⭐⭐ Unheard Voice",
            "⭐⭐⭐⭐ No Head Pats, Thank You!",
            "⭐⭐⭐⭐ Dressing Up Is Hard",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ A Dreamy Mountain Of Grapes",
            "⭐⭐⭐⭐ Unfamiliar Versions Of Me",
            "⭐⭐⭐⭐ Cheering Front And Center!",
            "⭐⭐⭐ Adding My Message!",
            "⭐⭐⭐⭐ First Thunder",
            "⭐⭐ Mystery Path Discovered?!",
            "⭐⭐⭐⭐ Lit By The Screen",
            "⭐⭐ Coloring SEKAI",
            "⭐⭐ Featuring Little Twin Stars",
            "⭐⭐⭐⭐ Share Your Memories",
            "⭐⭐ Brand New Stage",
            "⭐⭐ Original Style",
            "⭐⭐⭐⭐ Another Me",
            "⭐⭐⭐⭐ Leave It To Us!",
            "⭐⭐⭐ Mission Accomplished! High Five!",
            "⭐⭐⭐⭐ A Bridge To Mend Your Bond",
            "⭐⭐⭐⭐ Playing Tag With Lion Dance Robot",
            "⭐⭐ Let's Enjoy The School Festival♪",
            "⭐⭐⭐ Unspeakable Words",
            "⭐⭐⭐⭐ Be Quiet During The Movie!",
            "⭐⭐⭐⭐ You Can Rely On Me More♪",
            "⭐⭐ Bloomy Idol♪",
            "⭐⭐⭐⭐ Sending My Singing Voice",
            "⭐⭐⭐ Idol On Cake♪",
            "⭐⭐⭐⭐ The Arrogant Princess",
            "⭐⭐ Intelligent City Girl",
            "⭐⭐⭐⭐ The Girl From The Album",
            "⭐⭐ Pop Out SEKAI",
            "⭐⭐⭐⭐ A Tomboyish Melody",
            "⭐⭐⭐ Smile Night Time!",
            "⭐⭐⭐ The Reason We Met",
            "⭐⭐⭐⭐ Cupid Of Friendship",
            "⭐⭐⭐⭐ All To See You Smile",
            "⭐⭐⭐⭐ Heated Argument",
            "⭐⭐⭐ Sparkling Performance",
            "⭐⭐ Stage SEKAI",
            "⭐ Bursting With Energy!",
        ];
        const LEN_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/3/35/Happy_Anniversary%21%21_2025_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20251222153049",
            "https://static.wikia.nocookie.net/projectsekai/images/0/06/Happy_Anniversary%21%21_2024_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20241226150151",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e4/Happy_Anniversary%21%21_2023_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20231226171657",
            "https://static.wikia.nocookie.net/projectsekai/images/3/33/Happy_Anniversary%21%21_2022_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20221226161049",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5b/Happy_Anniversary%21%21_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20211227221517",
            "https://static.wikia.nocookie.net/projectsekai/images/4/40/American_Size_is_Full_of_Dream%3F.png/revision/latest/scale-to-width-down/800?cb=20260914072910",
            "https://static.wikia.nocookie.net/projectsekai/images/6/69/A_Fruitful_Chat_About_Len_T.png/revision/latest/scale-to-width-down/800?cb=20260829063544",
            "https://static.wikia.nocookie.net/projectsekai/images/6/62/Watching_Over_That_Choice_T.png/revision/latest/scale-to-width-down/800?cb=20260731215520",
            "https://static.wikia.nocookie.net/projectsekai/images/3/37/Little_Hero.png/revision/latest/scale-to-width-down/800?cb=20260620075510",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e6/Overlapping_Glimmers_T.png/revision/latest/scale-to-width-down/800?cb=20260517031347",
            "https://static.wikia.nocookie.net/projectsekai/images/3/37/A_Surprising_Early_Visitor_T.png/revision/latest/scale-to-width-down/800?cb=20260430093416",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0d/Pointing_Out_The_Only_Path_Ahead_T.png/revision/latest/scale-to-width-down/800?cb=20260228030817",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ea/The_Stage_Expert_T.png/revision/latest/scale-to-width-down/800?cb=20251221031545",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d0/A_Cheer_And_A_Grin_T.png/revision/latest/scale-to-width-down/800?cb=20251120060034",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1d/Arms_Laden_With_Snacks_T.png/revision/latest/scale-to-width-down/800?cb=20250906030319",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4a/Sharing_Deliciousness_T.png/revision/latest/scale-to-width-down/800?cb=20250822030019",
            "https://static.wikia.nocookie.net/projectsekai/images/d/da/In_Her_Time_Of_Need_T.png/revision/latest/scale-to-width-down/800?cb=20250430030403",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5e/Energetic_Idol.png/revision/latest/scale-to-width-down/800?cb=20250215060403",
            "https://static.wikia.nocookie.net/projectsekai/images/6/64/Sending_An_Extra_Special_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20250131030350",
            "https://static.wikia.nocookie.net/projectsekai/images/9/91/Let%27s_Enjoy_The_Movie%21_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20250117204913",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f1/Big-Time_Breakfast_T.png/revision/latest/scale-to-width-down/800?cb=20250111035437",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fc/Cheers_%E2%98%86_For_%E2%98%86_You%21_T.png/revision/latest/scale-to-width-down/800?cb=20241120030648",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d8/Swimming_In_Cider_T.png/revision/latest/scale-to-width-down/800?cb=20240920030748",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b7/Always_The_Best_Partners_T.png/revision/latest/scale-to-width-down/800?cb=20240817030147",
            "https://static.wikia.nocookie.net/projectsekai/images/7/76/Let_Individuality_Shine.png/revision/latest/scale-to-width-down/800?cb=20240610062409",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7e/Joint_Training%21_T.png/revision/latest/scale-to-width-down/800?cb=20240523053206",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5a/An_Intriguing_Exhibition_T.png/revision/latest/scale-to-width-down/800?cb=20240410115530",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d8/To_Give_Them_Strength.png/revision/latest/scale-to-width-down/800?cb=20240109120402",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d9/Featuring_Little_Twin_Stars_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20231205044605",
            "https://static.wikia.nocookie.net/projectsekai/images/2/20/Ideal_Protagonist_T.png/revision/latest/scale-to-width-down/800?cb=20231130081103",
            "https://static.wikia.nocookie.net/projectsekai/images/4/43/Excited_For_The_Journey_T.png/revision/latest/scale-to-width-down/800?cb=20231031085517",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fa/Brand_New_Street_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20230930031416",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Original_Style_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20230930030728",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0f/Heartfelt_Performance_T.png/revision/latest/scale-to-width-down/800?cb=20260409074901",
            "https://static.wikia.nocookie.net/projectsekai/images/3/31/We_Would_Know_T.png/revision/latest/scale-to-width-down/800?cb=20230620030010",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1e/Kindness_In_A_Ribbon_T.png/revision/latest/scale-to-width-down/800?cb=20231122205048",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5f/My_Cheer_For_You_T.png/revision/latest/scale-to-width-down/800?cb=20230330043732",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ed/Gifts_Give_Form_To_Feelings.png/revision/latest/scale-to-width-down/800?cb=20230131181106",
            "https://static.wikia.nocookie.net/projectsekai/images/8/82/A_Treasure_Chest_Of_Fun_T.png/revision/latest/scale-to-width-down/800?cb=20230110030052",
            "https://static.wikia.nocookie.net/projectsekai/images/3/33/Ways_To_Get_Involved.png/revision/latest/scale-to-width-down/800?cb=20221120113637",
            "https://static.wikia.nocookie.net/projectsekai/images/c/ce/My_Own_Way_Of_Being_Cool%21_T.png/revision/latest/scale-to-width-down/800?cb=20220909131403",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d6/A_Moment_After_School_T.png/revision/latest/scale-to-width-down/800?cb=20220721032329",
            "https://static.wikia.nocookie.net/projectsekai/images/9/92/Shyly_Greeting_While_Hiding_T.png/revision/latest/scale-to-width-down/800?cb=20220610030331",
            "https://static.wikia.nocookie.net/projectsekai/images/8/85/Surrounded_by_Spring-Colored_Sweets_T.png/revision/latest/scale-to-width-down/800?cb=20220330144456",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6b/Innocent_Squire.png/revision/latest/scale-to-width-down/800?cb=20260111061237",
            "https://static.wikia.nocookie.net/projectsekai/images/6/61/Uncontrollable_Curiosity_T.png/revision/latest/scale-to-width-down/800?cb=20220329204236",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0e/The_Twin_Servant_T.png/revision/latest/scale-to-width-down/800?cb=20211213065144",
            "https://static.wikia.nocookie.net/projectsekai/images/1/11/Putting_Feelings_Into_Action.png/revision/latest/scale-to-width-down/800?cb=20211111165057",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6c/Even_Though_She%27s_My_Partner_T.png/revision/latest/scale-to-width-down/800?cb=20240330175816",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Prince_Of_The_Stage_T.png/revision/latest/scale-to-width-down/800?cb=20210810132029",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3b/My_Dancing_Shoes%21_T.png/revision/latest/scale-to-width-down/800?cb=20210720191948",
            "https://static.wikia.nocookie.net/projectsekai/images/2/25/Sparkling_Curiosity%E2%98%86_T.png/revision/latest/scale-to-width-down/800?cb=20210531075437",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b5/In_The_Best_Way_Possible%21_T.png/revision/latest/scale-to-width-down/800?cb=20210228085024",
            "https://static.wikia.nocookie.net/projectsekai/images/5/51/Sentimental_Melody.png/revision/latest/scale-to-width-down/800?cb=20210129131242",
            "https://static.wikia.nocookie.net/projectsekai/images/5/51/Absolute_Strongest_Duo%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20221124015052",
            "https://static.wikia.nocookie.net/projectsekai/images/d/dc/New_Troupe_Member%21_T.png/revision/latest/scale-to-width-down/800?cb=20220522150650",
            "https://static.wikia.nocookie.net/projectsekai/images/1/13/Reluctant_Reconciliation_T.png/revision/latest/scale-to-width-down/800?cb=20220522163032",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b8/Street_SEKAI_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20220522154059",
            "https://static.wikia.nocookie.net/projectsekai/images/3/35/Bursting_With_Power%21.png/revision/latest/scale-to-width-down/800?cb=20230807092130",
        ];
        const LEN_CAPTIONS: &[&str] = &[
            "🎂 Happy Anniversary!! 2025",
            "🎂 Happy Anniversary!! 2024",
            "🎂 Happy Anniversary!! 2023",
            "🎂 Happy Anniversary!! 2022",
            "🎂 Happy Anniversary!!",
            "⭐⭐ American Size is Full of Dream?",
            "⭐⭐⭐⭐ A Fruitful Chat About Len",
            "⭐⭐⭐ Watching Over That Choice",
            "⭐⭐ Little Hero",
            "⭐⭐⭐⭐ Overlapping Glimmers",
            "⭐⭐⭐⭐ A Surprising Early Visitor",
            "⭐⭐⭐⭐ Pointing Out The Only Path Ahead",
            "⭐⭐⭐⭐ The Stage Expert",
            "⭐⭐⭐ A Cheer And A Grin",
            "⭐⭐⭐⭐ Arms Laden With Snacks",
            "⭐⭐⭐⭐ Sharing Deliciousness",
            "⭐⭐⭐⭐ In Her Time Of Need",
            "⭐⭐ Energetic Idol",
            "⭐⭐⭐⭐ Sending An Extra Special Heart",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ Big-Time Breakfast",
            "⭐⭐⭐⭐ Cheers ☆ For ☆ You!",
            "⭐⭐⭐⭐ Swimming In Cider",
            "⭐⭐⭐⭐ Always The Best Partners",
            "⭐⭐ Let Individuality Shine",
            "⭐⭐⭐⭐ Joint Training!",
            "⭐⭐⭐⭐ An Intriguing Exhibition",
            "⭐⭐ To Give Them Strength",
            "⭐⭐ Featuring Little Twin Stars",
            "⭐⭐⭐⭐ Ideal Protagonist",
            "⭐⭐⭐ Excited For The Journey",
            "⭐⭐ Brand New Street",
            "⭐⭐ Original Style",
            "⭐⭐⭐⭐ Heartfelt Performance",
            "⭐⭐⭐⭐ We Would Know",
            "⭐⭐⭐ Kindness In A Ribbon",
            "⭐⭐⭐⭐ My Cheer For You",
            "⭐⭐ Gifts Give Form To Feelings",
            "⭐⭐⭐⭐ A Treasure Chest Of Fun",
            "⭐⭐ Ways To Get Involved",
            "⭐⭐⭐ My Own Way Of Being Cool!",
            "⭐⭐⭐⭐ A Moment After School",
            "⭐⭐⭐⭐ Shyly Greeting While Hiding",
            "⭐⭐⭐⭐ Surrounded by Spring-Colored Sweets",
            "⭐⭐ Innocent Squire",
            "⭐⭐⭐⭐ Uncontrollable Curiosity",
            "⭐⭐⭐⭐ The Twin Servant",
            "⭐⭐ Putting Feelings Into Action",
            "⭐⭐⭐ Even Though She's My Partner",
            "⭐⭐⭐⭐ Prince Of The Stage",
            "⭐⭐⭐⭐ My Dancing Shoes!",
            "⭐⭐⭐⭐ Sparkling Curiosity☆",
            "⭐⭐⭐ In The Best Way Possible!",
            "⭐⭐ Sentimental Melody",
            "⭐⭐⭐⭐ Absolute Strongest Duo?!",
            "⭐⭐⭐⭐ New Troupe Member!",
            "⭐⭐⭐ Reluctant Reconciliation",
            "⭐⭐ Street SEKAI",
            "⭐ Bursting With Power!",
        ];
        const KAITO_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/7/74/Happy_Anniversary%21%21_2026_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20260212150037",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4a/Happy_Anniversary%21%21_2025_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20250216153336",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b2/Happy_Anniversary%21%21_2024_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20240216180610",
            "https://static.wikia.nocookie.net/projectsekai/images/0/06/Happy_Anniversary%21%21_2023_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20230216170149",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c0/Happy_Anniversary%21%21_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20220216220729",
            "https://static.wikia.nocookie.net/projectsekai/images/1/13/The_Resolve_to_Stay_Close_Together_T.png/revision/latest/scale-to-width-down/800?cb=20261211031234",
            "https://static.wikia.nocookie.net/projectsekai/images/d/db/Putting_My_Eager_Feelings_On_A_Spoon_T.png/revision/latest/scale-to-width-down/800?cb=20260829063837",
            "https://static.wikia.nocookie.net/projectsekai/images/9/98/Advice_From_Personal_Experience_T.png/revision/latest/scale-to-width-down/800?cb=20260809060308",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4b/Seeing_You_Off_To_The_Sky_T.png/revision/latest/scale-to-width-down/800?cb=20260719031341",
            "https://static.wikia.nocookie.net/projectsekai/images/c/ce/SEKAI%27s_Idea_Man_T.png/revision/latest/scale-to-width-down/800?cb=20260531030130",
            "https://static.wikia.nocookie.net/projectsekai/images/3/36/Welcome_To_The_Party%21.png/revision/latest/scale-to-width-down/800?cb=20260508061515",
            "https://static.wikia.nocookie.net/projectsekai/images/3/39/Gushing_Fan_Spirit.png/revision/latest/scale-to-width-down/800?cb=20260310064714",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0a/To_Those_Running_At_Full_Speed_T.png/revision/latest/scale-to-width-down/800?cb=20260121044037",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Witness_To_Unwavering_Individuality_T.png/revision/latest/scale-to-width-down/800?cb=20251031030421",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1b/At_The_Mercy_Of_The_Mysterious_T.png/revision/latest/scale-to-width-down/800?cb=20250906030333",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d7/Idol_Fan_In_SEKAI.png/revision/latest/scale-to-width-down/800?cb=20250723062810",
            "https://static.wikia.nocookie.net/projectsekai/images/9/98/The_Ones_Close_To_Me_T.png/revision/latest/scale-to-width-down/800?cb=20250707030153",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c4/A_Reassuring_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20250422030210",
            "https://static.wikia.nocookie.net/projectsekai/images/9/99/Dashing_Idol.png/revision/latest/scale-to-width-down/800?cb=20250215060405",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5f/Let%27s_Enjoy_The_Movie%21_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20250117204914",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c2/Natural_Juggler%21_T.png/revision/latest/scale-to-width-down/800?cb=20241231030059",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c9/If_You_Want_Heat_T.png/revision/latest/scale-to-width-down/800?cb=20241021092650",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d8/Icy_Quarrel_T.png/revision/latest/scale-to-width-down/800?cb=20241012091123",
            "https://static.wikia.nocookie.net/projectsekai/images/5/58/Wanting_To_Give_A_Push_T.png/revision/latest/scale-to-width-down/800?cb=20240817030315",
            "https://static.wikia.nocookie.net/projectsekai/images/4/40/The_Ultimate_Performance_T.png/revision/latest/scale-to-width-down/800?cb=20240610060515",
            "https://static.wikia.nocookie.net/projectsekai/images/3/39/A_Curious_Rascal_T.png/revision/latest/scale-to-width-down/800?cb=20240330042743",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1a/Supportive_Through_Struggles_T.png/revision/latest/scale-to-width-down/800?cb=20240322061712",
            "https://static.wikia.nocookie.net/projectsekai/images/3/30/The_Feelings_I%27ve_Watched_Over.png/revision/latest/scale-to-width-down/800?cb=20240308112034",
            "https://static.wikia.nocookie.net/projectsekai/images/3/35/Pick_A_Side%21_T.png/revision/latest/scale-to-width-down/800?cb=20240210090500",
            "https://static.wikia.nocookie.net/projectsekai/images/0/03/I_Can%27t_Sit_Back_T.png/revision/latest/scale-to-width-down/800?cb=20231220071412",
            "https://static.wikia.nocookie.net/projectsekai/images/3/37/Featuring_AHIRUNOPEKKLE.png/revision/latest/scale-to-width-down/800?cb=20231205050442",
            "https://static.wikia.nocookie.net/projectsekai/images/4/49/A_Song_For_The_Restless_T.png/revision/latest/scale-to-width-down/800?cb=20230930062327",
            "https://static.wikia.nocookie.net/projectsekai/images/1/10/Brand_New_Wonderland_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20230930031414",
            "https://static.wikia.nocookie.net/projectsekai/images/7/70/Original_Style_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20230930030726",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5a/Ulterior_Motive.png/revision/latest/scale-to-width-down/800?cb=20230831061358",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Their_Journey_That_I%27ve_Watched_T.png/revision/latest/scale-to-width-down/800?cb=20230721030008",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d1/Trust_In_Your_Acts_Of_Support_T.png/revision/latest/scale-to-width-down/800?cb=20230520030028",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Faith_In_Unfading_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20230421135226",
            "https://static.wikia.nocookie.net/projectsekai/images/2/21/Fury_Incarnate_T.png/revision/latest/scale-to-width-down/800?cb=20230321070509",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b9/It%27s_All_In_The_Mixing%21_T.png/revision/latest/scale-to-width-down/800?cb=20230228031622",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7b/What_Style_Would_Be_Good%3F_T.png/revision/latest/scale-to-width-down/800?cb=20221221031700",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6e/Strumming_Supporter.png/revision/latest/scale-to-width-down/800?cb=20221111173753",
            "https://static.wikia.nocookie.net/projectsekai/images/0/08/Mentors_We_Can_Count_On.png/revision/latest/scale-to-width-down/800?cb=20221126165834",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a1/It%27s_About_The_Particulars%2C_No%3F_T.png/revision/latest/scale-to-width-down/800?cb=20220920032100",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1f/Facing_Your_Song_T.png/revision/latest/scale-to-width-down/800?cb=20220721063641",
            "https://static.wikia.nocookie.net/projectsekai/images/1/18/Delicious_Pancakes_For_Everyone%21_T.png/revision/latest/scale-to-width-down/800?cb=20220520030646",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e2/It%27s_Okay%2C_Everyone_T.png/revision/latest/scale-to-width-down/800?cb=20220330144743",
            "https://static.wikia.nocookie.net/projectsekai/images/1/14/An_Unfamiliar_Liveliness_T.png/revision/latest/scale-to-width-down/800?cb=20220218142654",
            "https://static.wikia.nocookie.net/projectsekai/images/6/63/The_Greedy_Judge_T.png/revision/latest/scale-to-width-down/800?cb=20211213071446",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d1/Idol_-_Manager%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20211210075912",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d5/Conversing_Through_Sound_Alone_T.png/revision/latest/scale-to-width-down/800?cb=20220522171516",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/The_Troupe_Leader%27s_Day_Off_T.png/revision/latest/scale-to-width-down/800?cb=20210820071234",
            "https://static.wikia.nocookie.net/projectsekai/images/3/39/A_Cheshire_Smile.png/revision/latest/scale-to-width-down/800?cb=20220522171159",
            "https://static.wikia.nocookie.net/projectsekai/images/0/00/A_Lively_DJ_Appears%3F_T.png/revision/latest/scale-to-width-down/800?cb=20210430133945",
            "https://static.wikia.nocookie.net/projectsekai/images/a/aa/Secret_Guidance_T.png/revision/latest/scale-to-width-down/800?cb=20201210063834",
            "https://static.wikia.nocookie.net/projectsekai/images/d/dd/A_Chat_With_The_Lost_T.png/revision/latest/scale-to-width-down/800?cb=20240810180348",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2b/Troupe_Positions_Open%21_T.png/revision/latest/scale-to-width-down/800?cb=20220522165035",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fc/Wonderland_SEKAI_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20220522154231",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6b/Cool_Blue_Melody.png/revision/latest/scale-to-width-down/800?cb=20230807095539",
        ];
        const KAITO_CAPTIONS: &[&str] = &[
            "🎂 Happy Anniversary!! 2026",
            "🎂 Happy Anniversary!! 2025",
            "🎂 Happy Anniversary!! 2024",
            "🎂 Happy Anniversary!! 2023",
            "🎂 Happy Anniversary!!",
            "⭐⭐⭐⭐ The Resolve to Stay Close Together",
            "⭐⭐⭐⭐ Putting My Eager Feelings On A Spoon",
            "⭐⭐⭐ Advice From Personal Experience",
            "⭐⭐⭐⭐ Seeing You Off To The Sky",
            "⭐⭐⭐⭐ SEKAI's Idea Man",
            "⭐⭐ Welcome To The Party!",
            "⭐⭐ Gushing Fan Spirit",
            "⭐⭐⭐⭐ To Those Running At Full Speed",
            "⭐⭐⭐⭐ Witness To Unwavering Individuality",
            "⭐⭐⭐⭐ At The Mercy Of The Mysterious",
            "⭐⭐ Idol Fan In SEKAI",
            "⭐⭐⭐⭐ The Ones Close To Me",
            "⭐⭐⭐⭐ A Reassuring Smile",
            "⭐⭐ Dashing Idol",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ Natural Juggler!",
            "⭐⭐⭐ If You Want Heat",
            "⭐⭐⭐⭐ Icy Quarrel",
            "⭐⭐⭐⭐ Wanting To Give A Push",
            "⭐⭐⭐⭐ The Ultimate Performance",
            "⭐⭐⭐⭐ A Curious Rascal",
            "⭐⭐⭐ Supportive Through Struggles",
            "⭐⭐ The Feelings I've Watched Over",
            "⭐⭐⭐⭐ Pick A Side!",
            "⭐⭐⭐⭐ I Can't Sit Back",
            "⭐⭐ Featuring AHIRUNOPEKKLE",
            "⭐⭐⭐⭐ A Song For The Restless",
            "⭐⭐ Brand New Wonderland",
            "⭐⭐ Original Style",
            "⭐⭐ Ulterior Motive",
            "⭐⭐⭐⭐ Their Journey That I've Watched",
            "⭐⭐⭐⭐ Trust In Your Acts Of Support",
            "⭐⭐⭐ Faith In Unfading Feelings",
            "⭐⭐⭐ Fury Incarnate",
            "⭐⭐⭐⭐ It's All In The Mixing!",
            "⭐⭐⭐⭐ What Style Would Be Good?",
            "⭐⭐ Strumming Supporter",
            "⭐⭐ Mentors We Can Count On",
            "⭐⭐⭐⭐ It's About The Particulars, No?",
            "⭐⭐⭐ Facing Your Song",
            "⭐⭐⭐⭐ Delicious Pancakes For Everyone!",
            "⭐⭐⭐⭐ It's Okay, Everyone",
            "⭐⭐⭐⭐ An Unfamiliar Liveliness",
            "⭐⭐⭐⭐ The Greedy Judge",
            "⭐⭐⭐ Idol / Manager?!",
            "⭐⭐⭐⭐ Conversing Through Sound Alone",
            "⭐⭐⭐ The Troupe Leader's Day Off",
            "⭐⭐ A Cheshire Smile",
            "⭐⭐⭐⭐ A Lively DJ Appears?",
            "⭐⭐⭐⭐ Secret Guidance",
            "⭐⭐⭐⭐ A Chat With The Lost",
            "⭐⭐⭐ Troupe Positions Open!",
            "⭐⭐ Wonderland SEKAI",
            "⭐ Cool Blue Melody",
        ];
        const ICHIKA_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/0/0c/Happy_Birthday%21%21_2026_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20260818211650",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2c/Happy_Birthday%21%21_2025_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20260818061924",
            "https://static.wikia.nocookie.net/projectsekai/images/0/09/Happy_Birthday%21%21_2024_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20260818061919",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f6/Happy_Birthday%21%21_2023_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20260818211728",
            "https://static.wikia.nocookie.net/projectsekai/images/9/99/Happy_Birthday%21%21_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20260818062023",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e2/For_Now%2C_Stay_By_My_Side_T.png/revision/latest/scale-to-width-down/800?cb=20261012030022",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Quiet_And_Concentrated%21_T.png/revision/latest/scale-to-width-down/800?cb=20260930130417",
            "https://static.wikia.nocookie.net/projectsekai/images/8/88/Mozaik_Role_%28Reloaded%29_%28Card%29.png/revision/latest/scale-to-width-down/800?cb=20260903060505",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1e/A_Choice_Made_Without_Regret_T.png/revision/latest/scale-to-width-down/800?cb=20260731052412",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2d/The_Yakisoba_Bun_Museum_I_Long_For.png/revision/latest/scale-to-width-down/800?cb=20260430093608",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7d/Four_Mikus_T.png/revision/latest/scale-to-width-down/800?cb=20260418031003",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ea/Unexpected_Mistakes_Bring_Smiles_T.png/revision/latest/scale-to-width-down/800?cb=20260210070055",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0d/An_Enticing_VR_Concert.png/revision/latest/scale-to-width-down/800?cb=20251210060012",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Words_We_Weave_For_You_T.png/revision/latest/scale-to-width-down/800?cb=20251130030027",
            "https://static.wikia.nocookie.net/projectsekai/images/5/50/Waking_To_A_Shock_T.png/revision/latest/scale-to-width-down/800?cb=20251011030023",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f5/We%27re_With_You_T.png/revision/latest/scale-to-width-down/800?cb=20250715030348",
            "https://static.wikia.nocookie.net/projectsekai/images/6/64/Unformed_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20250623030152",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4f/My_All_In_This_Sound_T.png/revision/latest/scale-to-width-down/800?cb=20250330081142",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7d/A_Direct_Compliment_T.png/revision/latest/scale-to-width-down/800?cb=20250220060031",
            "https://static.wikia.nocookie.net/projectsekai/images/3/32/A_Picture_Of_Radiance.png/revision/latest/scale-to-width-down/800?cb=20250121060017",
            "https://static.wikia.nocookie.net/projectsekai/images/1/19/Let%27s_Enjoy_The_Movie%21_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20250117204901",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d8/A_Different_Me_T.png/revision/latest/scale-to-width-down/800?cb=20241031031556",
            "https://static.wikia.nocookie.net/projectsekai/images/0/03/Meeting_Miku_T.png/revision/latest/scale-to-width-down/800?cb=20240920030517",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1d/Our_Route_Ahead_T.png/revision/latest/scale-to-width-down/800?cb=20240717030036",
            "https://static.wikia.nocookie.net/projectsekai/images/5/53/No_Answers_Tonight_T.png/revision/latest/scale-to-width-down/800?cb=20240420061548",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ad/Before_A_Troubled_Pair_T.png/revision/latest/scale-to-width-down/800?cb=20240229040455",
            "https://static.wikia.nocookie.net/projectsekai/images/4/47/Take_Your_Time_T.png/revision/latest/scale-to-width-down/800?cb=20240210090341",
            "https://static.wikia.nocookie.net/projectsekai/images/1/15/Be_Careful_Of_Snatching%21_T.png/revision/latest/scale-to-width-down/800?cb=20231210064837",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4b/Featuring_Dear_Daniel.png/revision/latest/scale-to-width-down/800?cb=20231205034954",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6f/For_The_Perfect_Sound_T.png/revision/latest/scale-to-width-down/800?cb=20231022083601",
            "https://static.wikia.nocookie.net/projectsekai/images/6/63/New_Beginnings_T.png/revision/latest/scale-to-width-down/800?cb=20230930061708",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b8/Brand_New_Style_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20230930030732",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2b/The_Vow_In_My_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20230721030035",
            "https://static.wikia.nocookie.net/projectsekai/images/4/47/Escape_By_Sea_T.png/revision/latest/scale-to-width-down/800?cb=20230511142030",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6e/An_Awaited_Message_T.png/revision/latest/scale-to-width-down/800?cb=20230411070411",
            "https://static.wikia.nocookie.net/projectsekai/images/7/75/Warmth_In_The_Dim_Light_T.png/revision/latest/scale-to-width-down/800?cb=20230131030341",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1f/Nervous_Message_Of_Thanks.png/revision/latest/scale-to-width-down/800?cb=20230121082713",
            "https://static.wikia.nocookie.net/projectsekai/images/8/86/Connecting_Tones_T.png/revision/latest/scale-to-width-down/800?cb=20221111031334",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5f/Waiting_For_Inspiration_T.png/revision/latest/scale-to-width-down/800?cb=20220831030227",
            "https://static.wikia.nocookie.net/projectsekai/images/2/29/Let_Me_Hear_That_Song_T.png/revision/latest/scale-to-width-down/800?cb=20220721032339",
            "https://static.wikia.nocookie.net/projectsekai/images/d/dc/I_Have_To_Act_On_My_Own.png/revision/latest/scale-to-width-down/800?cb=20220630085713",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9e/Before_Thinking_About_It_T.png/revision/latest/scale-to-width-down/800?cb=20220421141555",
            "https://static.wikia.nocookie.net/projectsekai/images/d/df/Did_You_Hear_That%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20220218141153",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8a/CD_Encounter_T.png/revision/latest/scale-to-width-down/800?cb=20211130074159",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c9/Our_New_Song%27s_Goal_T.png/revision/latest/scale-to-width-down/800?cb=20211111165216",
            "https://static.wikia.nocookie.net/projectsekai/images/d/da/The_Starry_Sky_I_Saw_T.png/revision/latest/scale-to-width-down/800?cb=20211001234528",
            "https://static.wikia.nocookie.net/projectsekai/images/6/61/Star_Piece_Connection_T.png/revision/latest/scale-to-width-down/800?cb=20210911032143",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a5/An_Umbrella_Waiting_For_Clear_Skies.png/revision/latest/scale-to-width-down/800?cb=20210630081917",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b2/My_Feelings%2C_Your_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20210421120145",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0b/Hoping_For_Clear_Skies_T.png/revision/latest/scale-to-width-down/800?cb=20210403031045",
            "https://static.wikia.nocookie.net/projectsekai/images/5/52/Smiling_Once_More_T.png/revision/latest/scale-to-width-down/800?cb=20210110050055",
            "https://static.wikia.nocookie.net/projectsekai/images/9/97/Starry_Steps.png/revision/latest/scale-to-width-down/800?cb=20250910205118",
            "https://static.wikia.nocookie.net/projectsekai/images/7/70/Words_Before_Dawn_T.png/revision/latest/scale-to-width-down/800?cb=20220522145332",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Beyond_The_Sky_T.png/revision/latest/scale-to-width-down/800?cb=20220522154358",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b9/Leo_need_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20220522151246",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1d/Distant_Yet_Caring.png/revision/latest/scale-to-width-down/800?cb=20260507054752",
        ];
        const ICHIKA_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐⭐ For Now, Stay By My Side",
            "⭐⭐⭐ Quiet And Concentrated!",
            "⭐⭐⭐⭐ Mozaik Role (Reloaded) (Card)",
            "⭐⭐⭐⭐ A Choice Made Without Regret",
            "⭐⭐ The Yakisoba Bun Museum I Long For",
            "⭐⭐⭐⭐ Four Mikus",
            "⭐⭐⭐ Unexpected Mistakes Bring Smiles",
            "⭐⭐ An Enticing VR Concert",
            "⭐⭐⭐⭐ Words We Weave For You",
            "⭐⭐⭐⭐ Waking To A Shock",
            "⭐⭐⭐⭐ We're With You",
            "⭐⭐⭐⭐ Unformed Feelings",
            "⭐⭐⭐⭐ My All In This Sound",
            "⭐⭐⭐ A Direct Compliment",
            "⭐⭐ A Picture Of Radiance",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ A Different Me",
            "⭐⭐⭐⭐ Meeting Miku",
            "⭐⭐⭐⭐ Our Route Ahead",
            "⭐⭐⭐ No Answers Tonight",
            "⭐⭐⭐⭐ Before A Troubled Pair",
            "⭐⭐⭐⭐ Take Your Time",
            "⭐⭐⭐ Be Careful Of Snatching!",
            "⭐⭐ Featuring Dear Daniel",
            "⭐⭐⭐ For The Perfect Sound",
            "⭐⭐⭐⭐ New Beginnings",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐⭐ The Vow In My Heart",
            "⭐⭐⭐⭐ Escape By Sea",
            "⭐⭐⭐ An Awaited Message",
            "⭐⭐⭐⭐ Warmth In The Dim Light",
            "⭐⭐ Nervous Message Of Thanks",
            "⭐⭐⭐⭐ Connecting Tones",
            "⭐⭐⭐⭐ Waiting For Inspiration",
            "⭐⭐⭐⭐ Let Me Hear That Song",
            "⭐⭐ I Have To Act On My Own",
            "⭐⭐⭐⭐ Before Thinking About It",
            "⭐⭐⭐⭐ Did You Hear That?!",
            "⭐⭐⭐⭐ CD Encounter",
            "⭐⭐⭐ Our New Song's Goal",
            "⭐⭐⭐⭐ The Starry Sky I Saw",
            "⭐⭐⭐⭐ Star Piece Connection",
            "⭐⭐ An Umbrella Waiting For Clear Skies",
            "⭐⭐⭐ My Feelings, Your Heart",
            "⭐⭐⭐⭐ Hoping For Clear Skies",
            "⭐⭐⭐⭐ Smiling Once More",
            "⭐⭐ Starry Steps",
            "⭐⭐⭐⭐ Words Before Dawn",
            "⭐⭐⭐ Beyond The Sky",
            "⭐⭐ Leo/need",
            "⭐ Distant Yet Caring",
        ];
        const SAKI_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/6/6c/Happy_Birthday%21%21_2026_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20260504154652",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e8/Happy_Birthday%21%21_2025_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20250508150430",
            "https://static.wikia.nocookie.net/projectsekai/images/4/47/Happy_Birthday%21%21_2024_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20240508170031",
            "https://static.wikia.nocookie.net/projectsekai/images/8/81/Happy_Birthday%21%21_2023_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20230509103736",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bd/Happy_Birthday%21%21_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20220508150504",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4f/Next_Time_for_Sure%2C_With_Everyone_T.png/revision/latest/scale-to-width-down/800?cb=20261012071118",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e5/Feelings_Kept_Inside_T.png/revision/latest/scale-to-width-down/800?cb=20260930030952",
            "https://static.wikia.nocookie.net/projectsekai/images/8/81/The_Resignation_Of_That_Day_T.png/revision/latest/scale-to-width-down/800?cb=20260719031401",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b2/An_Unexpected_Encounter%21_T.png/revision/latest/scale-to-width-down/800?cb=20260430093315",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cf/A_Famous_Producer_Has_Arrived%21_T.png/revision/latest/scale-to-width-down/800?cb=20260210030031",
            "https://static.wikia.nocookie.net/projectsekai/images/a/aa/Truth_Lost_To_The_Wind_T.png/revision/latest/scale-to-width-down/800?cb=20251130030029",
            "https://static.wikia.nocookie.net/projectsekai/images/9/98/Picking_Up_On_Feelings%21.png/revision/latest/scale-to-width-down/800?cb=20251011060015",
            "https://static.wikia.nocookie.net/projectsekai/images/2/26/Lucky_Ice_Cream%21_T.png/revision/latest/scale-to-width-down/800?cb=20250930030104",
            "https://static.wikia.nocookie.net/projectsekai/images/2/29/The_Ace%21_T.png/revision/latest/scale-to-width-down/800?cb=20250623030149",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c4/Fun_Like_A_Dream_T.png/revision/latest/scale-to-width-down/800?cb=20250330081348",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cd/Hard-Knock_Meeting_T.png/revision/latest/scale-to-width-down/800?cb=20250228030039",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f4/Appreciation_Overflow%21_T.png/revision/latest/scale-to-width-down/800?cb=20250121030257",
            "https://static.wikia.nocookie.net/projectsekai/images/7/72/Let%27s_Enjoy_The_Movie%21_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20250117204905",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Visibly_%26_Audibly_Asleep_T.png/revision/latest/scale-to-width-down/800?cb=20241110061524",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Fun%2C_Happy_Music_T.png/revision/latest/scale-to-width-down/800?cb=20241031031555",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9b/Our_Dreams_Back_Then_T.png/revision/latest/scale-to-width-down/800?cb=20240920030608",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6f/Old_Piano_Trio.png/revision/latest/scale-to-width-down/800?cb=20240809065202",
            "https://static.wikia.nocookie.net/projectsekai/images/0/08/Because_We%27re_Together_T.png/revision/latest/scale-to-width-down/800?cb=20240717030104",
            "https://static.wikia.nocookie.net/projectsekai/images/3/38/In_My_Empty_Room_T.png/revision/latest/scale-to-width-down/800?cb=20240420033338",
            "https://static.wikia.nocookie.net/projectsekai/images/4/43/Wishes_Take_Flight_T.png/revision/latest/scale-to-width-down/800?cb=20240330035741",
            "https://static.wikia.nocookie.net/projectsekai/images/5/53/What_I_Want_From_A_Leader%3F.png/revision/latest/scale-to-width-down/800?cb=20240210090613",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b1/A_Year%27s_Worth_Of_Thanks.png/revision/latest/scale-to-width-down/800?cb=20231231180833",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b6/Featuring_Pompompurin_T.png/revision/latest/scale-to-width-down/800?cb=20231205054443",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f4/Excitement_Explosion.png/revision/latest/scale-to-width-down/800?cb=20231022083627",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f4/Brand_New_Style_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20230930030732",
            "https://static.wikia.nocookie.net/projectsekai/images/7/77/Embracing_Memories_T.png/revision/latest/scale-to-width-down/800?cb=20230911033539",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cc/Peeking_Around_The_Partition_T.png/revision/latest/scale-to-width-down/800?cb=20230731030106",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ed/See_You_At_The_Thank_You_Show%21.png/revision/latest/scale-to-width-down/800?cb=20230721160116",
            "https://static.wikia.nocookie.net/projectsekai/images/9/97/Feeling_Like_An_Incognito_Idol_T.png/revision/latest/scale-to-width-down/800?cb=20230515163644",
            "https://static.wikia.nocookie.net/projectsekai/images/4/45/Ready_To_Take_It_All_On_T.png/revision/latest/scale-to-width-down/800?cb=20230411030030",
            "https://static.wikia.nocookie.net/projectsekai/images/6/64/Simmered_Gently_and_Lovingly.png/revision/latest/scale-to-width-down/800?cb=20230228114236",
            "https://static.wikia.nocookie.net/projectsekai/images/d/db/Dozing_Off_In_Art_Class_T.png/revision/latest/scale-to-width-down/800?cb=20230121034125",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3f/Kindness_I_Can_Lean_On_T.png/revision/latest/scale-to-width-down/800?cb=20221111173734",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2a/You%27re_Really_Buff_Now%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20220831030216",
            "https://static.wikia.nocookie.net/projectsekai/images/d/df/Abyss_Of_Memories_T.png/revision/latest/scale-to-width-down/800?cb=20220721032339",
            "https://static.wikia.nocookie.net/projectsekai/images/6/60/The_Yummiest_Drink%21_T.png/revision/latest/scale-to-width-down/800?cb=20220421141543",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0e/Lessons_From_A_Future_Star_T.png/revision/latest/scale-to-width-down/800?cb=20220218151016",
            "https://static.wikia.nocookie.net/projectsekai/images/a/aa/An_Unexpected_Phone_Call_T.png/revision/latest/scale-to-width-down/800?cb=20220131152121",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0d/For_Our_Next_Show%21_T.png/revision/latest/scale-to-width-down/800?cb=20211112180846",
            "https://static.wikia.nocookie.net/projectsekai/images/7/76/Cookie_Cheer.png/revision/latest/scale-to-width-down/800?cb=20220522171315",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Magic_Show_Assistant%21_T.png/revision/latest/scale-to-width-down/800?cb=20210731070949",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c6/The_Feelings_We%27ve_Realized_T.png/revision/latest/scale-to-width-down/800?cb=20210630094918",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9c/Chatting_By_The_Window_T.png/revision/latest/scale-to-width-down/800?cb=20210421120137",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0c/The_Best_Doll_Festival%21_T.png/revision/latest/scale-to-width-down/800?cb=20210310053301",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cc/Unseen_Assistance_T.png/revision/latest/scale-to-width-down/800?cb=20210110045045",
            "https://static.wikia.nocookie.net/projectsekai/images/0/02/Most_Important_Wish_T.png/revision/latest/scale-to-width-down/800?cb=20201230090740",
            "https://static.wikia.nocookie.net/projectsekai/images/3/39/Sports_Festival_Committee%21.png/revision/latest/scale-to-width-down/800?cb=20201109065040",
            "https://static.wikia.nocookie.net/projectsekai/images/3/35/Rainy_Distance_T.png/revision/latest/scale-to-width-down/800?cb=20201117165041",
            "https://static.wikia.nocookie.net/projectsekai/images/5/51/100_Things_I_Want_To_Do_T.png/revision/latest/scale-to-width-down/800?cb=20220522154545",
            "https://static.wikia.nocookie.net/projectsekai/images/5/53/Leo_need_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20220522151527",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e2/The_Ever_Cheerful_One.png/revision/latest/scale-to-width-down/800?cb=20250910210043",
        ];
        const SAKI_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐ Next Time for Sure, With Everyone",
            "⭐⭐⭐⭐ Feelings Kept Inside",
            "⭐⭐⭐⭐ The Resignation Of That Day",
            "⭐⭐⭐⭐ An Unexpected Encounter!",
            "⭐⭐⭐⭐ A Famous Producer Has Arrived!",
            "⭐⭐⭐⭐ Truth Lost To The Wind",
            "⭐⭐ Picking Up On Feelings!",
            "⭐⭐⭐⭐ Lucky Ice Cream!",
            "⭐⭐⭐⭐ The Ace!",
            "⭐⭐⭐ Fun Like A Dream",
            "⭐⭐⭐⭐ Hard-Knock Meeting",
            "⭐⭐⭐⭐ Appreciation Overflow!",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐ Visibly & Audibly Asleep",
            "⭐⭐⭐⭐ Fun, Happy Music",
            "⭐⭐⭐⭐ Our Dreams Back Then",
            "⭐⭐ Old Piano Trio",
            "⭐⭐⭐⭐ Because We're Together",
            "⭐⭐⭐⭐ In My Empty Room",
            "⭐⭐⭐⭐ Wishes Take Flight",
            "⭐⭐ What I Want From A Leader?",
            "⭐⭐ A Year's Worth Of Thanks",
            "⭐⭐⭐⭐ Featuring Pompompurin",
            "⭐⭐ Excitement Explosion",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐⭐ Embracing Memories",
            "⭐⭐⭐⭐ Peeking Around The Partition",
            "⭐⭐ See You At The Thank You Show!",
            "⭐⭐⭐ Feeling Like An Incognito Idol",
            "⭐⭐⭐⭐ Ready To Take It All On",
            "⭐⭐ Simmered Gently and Lovingly",
            "⭐⭐⭐⭐ Dozing Off In Art Class",
            "⭐⭐⭐ Kindness I Can Lean On",
            "⭐⭐⭐⭐ You're Really Buff Now?!",
            "⭐⭐⭐⭐ Abyss Of Memories",
            "⭐⭐⭐⭐ The Yummiest Drink!",
            "⭐⭐⭐ Lessons From A Future Star",
            "⭐⭐⭐⭐ An Unexpected Phone Call",
            "⭐⭐⭐⭐ For Our Next Show!",
            "⭐⭐ Cookie Cheer",
            "⭐⭐⭐⭐ Magic Show Assistant!",
            "⭐⭐⭐⭐ The Feelings We've Realized",
            "⭐⭐⭐⭐ Chatting By The Window",
            "⭐⭐⭐⭐ The Best Doll Festival!",
            "⭐⭐⭐ Unseen Assistance",
            "⭐⭐⭐ Most Important Wish",
            "⭐⭐ Sports Festival Committee!",
            "⭐⭐⭐⭐ Rainy Distance",
            "⭐⭐⭐ 100 Things I Want To Do",
            "⭐⭐ Leo/need",
            "⭐ The Ever Cheerful One",
        ];
        const HONAMI_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/f/f8/Happy_Birthday%21%21_2026_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20261022154424",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a6/Happy_Birthday%21%21_2025_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20251022222514",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6f/Happy_Birthday%21%21_2024_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20241026150131",
            "https://static.wikia.nocookie.net/projectsekai/images/e/eb/Happy_Birthday%21%21_2023_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20231026151946",
            "https://static.wikia.nocookie.net/projectsekai/images/d/de/Happy_Birthday%21%21_2022_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20221026220744",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c2/Happy_Birthday%21%21_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20211027003216",
            "https://static.wikia.nocookie.net/projectsekai/images/4/46/Feelings_Left_Behind_T.png/revision/latest/scale-to-width-down/800?cb=20261012030022",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c3/A_Delicious_Cheer.png/revision/latest/scale-to-width-down/800?cb=20260731215556",
            "https://static.wikia.nocookie.net/projectsekai/images/9/93/The_Me_Right_Now_T.png/revision/latest/scale-to-width-down/800?cb=20260608032302",
            "https://static.wikia.nocookie.net/projectsekai/images/8/82/Because_Everyone_Was_Here_T.png/revision/latest/scale-to-width-down/800?cb=20260430093142",
            "https://static.wikia.nocookie.net/projectsekai/images/0/03/The_Feeling_Of_Being_In_This_World_T.png/revision/latest/scale-to-width-down/800?cb=20260228061001",
            "https://static.wikia.nocookie.net/projectsekai/images/1/12/Leader_and_Leader.png/revision/latest/scale-to-width-down/800?cb=20260210070336",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ed/Walking_An_Oblivious_Troublemaker_T.png/revision/latest/scale-to-width-down/800?cb=20251130030028",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d9/How_Does_It_Taste%3F_T.png/revision/latest/scale-to-width-down/800?cb=20251011030025",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a6/Featuring_Ringotchi.png/revision/latest/scale-to-width-down/800?cb=20250919044045",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ac/Noise_Gives_Way_To_Silence_T.png/revision/latest/scale-to-width-down/800?cb=20250715030347",
            "https://static.wikia.nocookie.net/projectsekai/images/1/16/Daydreams_For_The_Future_T.png/revision/latest/scale-to-width-down/800?cb=20250623030152",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ae/My_Past_Selves_T.png/revision/latest/scale-to-width-down/800?cb=20250330080830",
            "https://static.wikia.nocookie.net/projectsekai/images/7/77/Turning_Cherished_Pages_T.png/revision/latest/scale-to-width-down/800?cb=20250220030348",
            "https://static.wikia.nocookie.net/projectsekai/images/9/92/Let%27s_Enjoy_The_Movie%21_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20250117204905",
            "https://static.wikia.nocookie.net/projectsekai/images/9/93/On_The_Music_Video_Set_T.png/revision/latest/scale-to-width-down/800?cb=20241031031555",
            "https://static.wikia.nocookie.net/projectsekai/images/6/67/Discovering_The_Joys_Of_Drumming_T.png/revision/latest/scale-to-width-down/800?cb=20240920090531",
            "https://static.wikia.nocookie.net/projectsekai/images/4/49/Test_Of_Courage_2%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20240831030347",
            "https://static.wikia.nocookie.net/projectsekai/images/8/84/What_I_Couldn%27t_Say_T.png/revision/latest/scale-to-width-down/800?cb=20240717030132",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b9/Let%27s_All_Get_Along%E2%99%AA.png/revision/latest/scale-to-width-down/800?cb=20240420061559",
            "https://static.wikia.nocookie.net/projectsekai/images/f/ff/Fluffy_Break_Time_T.png/revision/latest/scale-to-width-down/800?cb=20240330044933",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7b/Guiding_Resolve_T.png/revision/latest/scale-to-width-down/800?cb=20240210090239",
            "https://static.wikia.nocookie.net/projectsekai/images/6/65/Featuring_MARRONCREAM.png/revision/latest/scale-to-width-down/800?cb=20231205035609",
            "https://static.wikia.nocookie.net/projectsekai/images/3/37/Looking_For_My_Answer_T.png/revision/latest/scale-to-width-down/800?cb=20231022071811",
            "https://static.wikia.nocookie.net/projectsekai/images/8/81/Brand_New_Style_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20230930030732",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5c/With_All_Our_Supporters_T.png/revision/latest/scale-to-width-down/800?cb=20230721145536",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d4/A_Bell_Of_Gratitude_And_Blessing_T.png/revision/latest/scale-to-width-down/800?cb=20230531030053",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2e/Just_Get_Over_This_Feeling_T.png/revision/latest/scale-to-width-down/800?cb=20230411030020",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cf/Beyond_A_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20230131181355",
            "https://static.wikia.nocookie.net/projectsekai/images/5/52/Aftermath_Of_Courage_T.png/revision/latest/scale-to-width-down/800?cb=20230121034127",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a5/With_A_Side_Of_Compassion_T.png/revision/latest/scale-to-width-down/800?cb=20221111031416",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b0/Getting_Our_Name_Out_There_T.png/revision/latest/scale-to-width-down/800?cb=20220930063800",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b4/How_Did_This_Happen%3F_T.png/revision/latest/scale-to-width-down/800?cb=20220909031842",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c0/The_Strength_To_Believe.png/revision/latest/scale-to-width-down/800?cb=20220831082846",
            "https://static.wikia.nocookie.net/projectsekai/images/7/74/The_Courage_I%27ve_Mustered_T.png/revision/latest/scale-to-width-down/800?cb=20220630030507",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e6/A_Piece_Of_Kindness_T.png/revision/latest/scale-to-width-down/800?cb=20220421141841",
            "https://static.wikia.nocookie.net/projectsekai/images/0/03/Cool_Rider_Lady.png/revision/latest/scale-to-width-down/800?cb=20220218143119",
            "https://static.wikia.nocookie.net/projectsekai/images/6/65/How_to_Spend_New_Year%27s_Eve_T.png/revision/latest/scale-to-width-down/800?cb=20211231153720",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3a/For_My_Dear_Childhood_Friends.png/revision/latest/scale-to-width-down/800?cb=20211130074501",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6b/Because_You%27re_Our_Dear_Friend_T.png/revision/latest/scale-to-width-down/800?cb=20211112180913",
            "https://static.wikia.nocookie.net/projectsekai/images/d/dc/Figuring_Out_What_I_Can_Do_T.png/revision/latest/scale-to-width-down/800?cb=20220522171607",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0e/Swimming_Lessons_in_the_Sea_T.png/revision/latest/scale-to-width-down/800?cb=20210731070852",
            "https://static.wikia.nocookie.net/projectsekai/images/6/63/Thinking_About_Friends_T.png/revision/latest/scale-to-width-down/800?cb=20210630082006",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f5/Unseen_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20210421120130",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7a/Even_Though_I_Shouldn%27t....png/revision/latest/scale-to-width-down/800?cb=20210310063503",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3b/Welcome_To_The_Nightmare_T.png/revision/latest/scale-to-width-down/800?cb=20210208092256",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cc/Grateful_For_Courage_T.png/revision/latest/scale-to-width-down/800?cb=20210110045409",
            "https://static.wikia.nocookie.net/projectsekai/images/5/52/Rest_Well_T.png/revision/latest/scale-to-width-down/800?cb=20201112214602",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7d/Unchanging_Flavor_T.png/revision/latest/scale-to-width-down/800?cb=20220522155116",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a2/Leo_need_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20201109053609",
            "https://static.wikia.nocookie.net/projectsekai/images/0/06/The_Kind_Honor_Student.png/revision/latest/scale-to-width-down/800?cb=20250910210122",
        ];
        const HONAMI_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!! 2022",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐⭐ Feelings Left Behind",
            "⭐⭐ A Delicious Cheer",
            "⭐⭐⭐⭐ The Me Right Now",
            "⭐⭐⭐⭐ Because Everyone Was Here",
            "⭐⭐⭐ The Feeling Of Being In This World",
            "⭐⭐ Leader and Leader",
            "⭐⭐⭐⭐ Walking An Oblivious Troublemaker",
            "⭐⭐⭐⭐ How Does It Taste?",
            "⭐⭐ Featuring Ringotchi",
            "⭐⭐⭐⭐ Noise Gives Way To Silence",
            "⭐⭐⭐⭐ Daydreams For The Future",
            "⭐⭐⭐⭐ My Past Selves",
            "⭐⭐⭐⭐ Turning Cherished Pages",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ On The Music Video Set",
            "⭐⭐⭐ Discovering The Joys Of Drumming",
            "⭐⭐⭐⭐ Test Of Courage 2?!",
            "⭐⭐⭐⭐ What I Couldn't Say",
            "⭐⭐ Let's All Get Along♪",
            "⭐⭐⭐⭐ Fluffy Break Time",
            "⭐⭐⭐⭐ Guiding Resolve",
            "⭐⭐ Featuring MARRONCREAM",
            "⭐⭐⭐⭐ Looking For My Answer",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐ With All Our Supporters",
            "⭐⭐⭐⭐ A Bell Of Gratitude And Blessing",
            "⭐⭐⭐⭐ Just Get Over This Feeling",
            "⭐⭐⭐ Beyond A Smile",
            "⭐⭐⭐⭐ Aftermath Of Courage",
            "⭐⭐⭐⭐ With A Side Of Compassion",
            "⭐⭐⭐ Getting Our Name Out There",
            "⭐⭐⭐⭐ How Did This Happen?",
            "⭐⭐ The Strength To Believe",
            "⭐⭐⭐⭐ The Courage I've Mustered",
            "⭐⭐⭐⭐ A Piece Of Kindness",
            "⭐⭐ Cool Rider Lady",
            "⭐⭐⭐⭐ How to Spend New Year's Eve",
            "⭐⭐ For My Dear Childhood Friends",
            "⭐⭐⭐⭐ Because You're Our Dear Friend",
            "⭐⭐⭐⭐ Figuring Out What I Can Do",
            "⭐⭐⭐⭐ Swimming Lessons in the Sea",
            "⭐⭐⭐ Thinking About Friends",
            "⭐⭐⭐⭐ Unseen Feelings",
            "⭐⭐ Even Though I Shouldn't...",
            "⭐⭐⭐⭐ Welcome To The Nightmare",
            "⭐⭐⭐⭐ Grateful For Courage",
            "⭐⭐⭐ Rest Well",
            "⭐⭐⭐ Unchanging Flavor",
            "⭐⭐ Leo/need",
            "⭐ The Kind Honor Student",
        ];
        const SHIHO_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/e/ed/Happy_Birthday%21%21_2026_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20260103193139",
            "https://static.wikia.nocookie.net/projectsekai/images/e/eb/Happy_Birthday%21%21_2025_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20250107164523",
            "https://static.wikia.nocookie.net/projectsekai/images/a/aa/Happy_Birthday%21%21_2024_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20240107232216",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/Happy_Birthday%21%21_2023_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20230107185833",
            "https://static.wikia.nocookie.net/projectsekai/images/6/66/Happy_Birthday%21%21_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20220108000553",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2f/This_Dream_I%27m_Aiming_For.png/revision/latest/scale-to-width-down/800?cb=20261012071126",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f7/Something_Lurking_Deep_Within_My_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20260731052518",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2b/Putting_In_Feelings_And_Passion_T.png/revision/latest/scale-to-width-down/800?cb=20260517030531",
            "https://static.wikia.nocookie.net/projectsekai/images/2/25/Picture_Books_Together_T.png/revision/latest/scale-to-width-down/800?cb=20260430093533",
            "https://static.wikia.nocookie.net/projectsekai/images/9/96/Making_My_%22Present%22_Self_Resound_T.png/revision/latest/scale-to-width-down/800?cb=20260210030033",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f1/This_Seemingly_Sunny_Moment_T.png/revision/latest/scale-to-width-down/800?cb=20251231030107",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4e/I_Suggest_Soy_Sauce_Ramen.png/revision/latest/scale-to-width-down/800?cb=20251130060023",
            "https://static.wikia.nocookie.net/projectsekai/images/d/de/Daily_Routine_T.png/revision/latest/scale-to-width-down/800?cb=20251011030025",
            "https://static.wikia.nocookie.net/projectsekai/images/0/09/Looking_Up_At_The_Stars_T.png/revision/latest/scale-to-width-down/800?cb=20250919040356",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f7/The_Moment_I_Rise_T.png/revision/latest/scale-to-width-down/800?cb=20250715060203",
            "https://static.wikia.nocookie.net/projectsekai/images/5/54/Chatting_With_The_Band_T.png/revision/latest/scale-to-width-down/800?cb=20250623030153",
            "https://static.wikia.nocookie.net/projectsekai/images/7/79/Go_With_The_Flow_T.png/revision/latest/scale-to-width-down/800?cb=20250330081044",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c8/Hugs_Of_Friendship%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20250228060035",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fa/Let%27s_Enjoy_The_Movie%21_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20250117204906",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e6/An_Autumn_Breeze_At_Sunset_T.png/revision/latest/scale-to-width-down/800?cb=20241110030319",
            "https://static.wikia.nocookie.net/projectsekai/images/1/19/Waiting_For_Our_Turn.png/revision/latest/scale-to-width-down/800?cb=20241031081014",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ad/Not_Used_To_Makeup_T.png/revision/latest/scale-to-width-down/800?cb=20240930030652",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b5/Unchanging_Feelings.png/revision/latest/scale-to-width-down/800?cb=20240920085329",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a6/When_To_Board_This_Train_T.png/revision/latest/scale-to-width-down/800?cb=20240818143423",
            "https://static.wikia.nocookie.net/projectsekai/images/5/52/Any_Fun_Stories%3F_T.png/revision/latest/scale-to-width-down/800?cb=20240531071027",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4b/Snacks_In_Hand_T.png/revision/latest/scale-to-width-down/800?cb=20240420033525",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b8/Imagining_That_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20240210090544",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b9/With_Some_Embarrassment_T.png/revision/latest/scale-to-width-down/800?cb=20240102193752",
            "https://static.wikia.nocookie.net/projectsekai/images/d/dc/Concealed_Joy_T.png/revision/latest/scale-to-width-down/800?cb=20231210043913",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3a/Featuring_SUGARBUNNIES.png/revision/latest/scale-to-width-down/800?cb=20231205035731",
            "https://static.wikia.nocookie.net/projectsekai/images/c/ca/The_First_Notes_T.png/revision/latest/scale-to-width-down/800?cb=20231022071719",
            "https://static.wikia.nocookie.net/projectsekai/images/9/96/Brand_New_Style_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20230930030731",
            "https://static.wikia.nocookie.net/projectsekai/images/6/68/Can%27t_Beat_That_Stare_T.png/revision/latest/scale-to-width-down/800?cb=20230911033538",
            "https://static.wikia.nocookie.net/projectsekai/images/0/03/Because_Today_Is_Special_T.png/revision/latest/scale-to-width-down/800?cb=20230721030022",
            "https://static.wikia.nocookie.net/projectsekai/images/5/56/Technical_Expert.png/revision/latest/scale-to-width-down/800?cb=20230411070510",
            "https://static.wikia.nocookie.net/projectsekai/images/6/60/Our_Sounds_Combined_T.png/revision/latest/scale-to-width-down/800?cb=20230330044502",
            "https://static.wikia.nocookie.net/projectsekai/images/2/25/Important_Preparations_T.png/revision/latest/scale-to-width-down/800?cb=20230121034124",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8e/Leo-need_Have_Fun_In_The_Snow.png/revision/latest/scale-to-width-down/800?cb=20221221075737",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f3/Getting_Closer_At_The_School_Festival_T.png/revision/latest/scale-to-width-down/800?cb=20221031030106",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f7/An_All-Out_Performance_T.png/revision/latest/scale-to-width-down/800?cb=20220831030241",
            "https://static.wikia.nocookie.net/projectsekai/images/5/59/Head-On_Rematch.png/revision/latest/scale-to-width-down/800?cb=20220721063556",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0a/The_Right_Path_For_Me_T.png/revision/latest/scale-to-width-down/800?cb=20220630030719",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f8/How_Things_Develop_From_Here_T.png/revision/latest/scale-to-width-down/800?cb=20220421141829",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cb/Filled_With_My_%22Thanks%22_T.png/revision/latest/scale-to-width-down/800?cb=20240630090755",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ad/An_Old_Wish_T.png/revision/latest/scale-to-width-down/800?cb=20220218141919",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f7/Sound_%26_Calligraphy.png/revision/latest/scale-to-width-down/800?cb=20211231153825",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2e/Hurtful_Words_T.png/revision/latest/scale-to-width-down/800?cb=20211112180859",
            "https://static.wikia.nocookie.net/projectsekai/images/b/ba/We%27re_Doing_A_Debrief_Right_After_T.png/revision/latest/scale-to-width-down/800?cb=20220522171430",
            "https://static.wikia.nocookie.net/projectsekai/images/2/24/What_Made_My_Sadness_Go_Away_T.png/revision/latest/scale-to-width-down/800?cb=20210831124854",
            "https://static.wikia.nocookie.net/projectsekai/images/6/68/Lunchtime_Chat_T.png/revision/latest/scale-to-width-down/800?cb=20210630105112",
            "https://static.wikia.nocookie.net/projectsekai/images/4/43/The_Answer_I_Found_T.png/revision/latest/scale-to-width-down/800?cb=20210421120123",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Bonds_And_Grief_T.png/revision/latest/scale-to-width-down/800?cb=20210208085534",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5c/Varied_Kindness.png/revision/latest/scale-to-width-down/800?cb=20210110044813",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bc/Recognizable_Passion_T.png/revision/latest/scale-to-width-down/800?cb=20201028121510",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1e/Lingering_Melody_T.png/revision/latest/scale-to-width-down/800?cb=20220522155229",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e4/Leo_need_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20220522151627",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f9/Distant_Loner.png/revision/latest/scale-to-width-down/800?cb=20250911070957",
        ];
        const SHIHO_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐ This Dream I'm Aiming For",
            "⭐⭐⭐⭐ Something Lurking Deep Within My Heart",
            "⭐⭐⭐⭐ Putting In Feelings And Passion",
            "⭐⭐⭐ Picture Books Together",
            "⭐⭐⭐⭐ Making My \"Present\" Self Resound",
            "⭐⭐⭐⭐ This Seemingly Sunny Moment",
            "⭐⭐ I Suggest Soy Sauce Ramen",
            "⭐⭐⭐⭐ Daily Routine",
            "⭐⭐⭐⭐ Looking Up At The Stars",
            "⭐⭐⭐ The Moment I Rise",
            "⭐⭐⭐⭐ Chatting With The Band",
            "⭐⭐⭐⭐ Go With The Flow",
            "⭐⭐⭐ Hugs Of Friendship♪",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ An Autumn Breeze At Sunset",
            "⭐⭐ Waiting For Our Turn",
            "⭐⭐⭐⭐ Not Used To Makeup",
            "⭐⭐ Unchanging Feelings",
            "⭐⭐⭐⭐ When To Board This Train",
            "⭐⭐⭐ Any Fun Stories?",
            "⭐⭐⭐⭐ Snacks In Hand",
            "⭐⭐⭐ Imagining That Smile",
            "⭐⭐⭐⭐ With Some Embarrassment",
            "⭐⭐⭐⭐ Concealed Joy",
            "⭐⭐ Featuring SUGARBUNNIES",
            "⭐⭐⭐⭐ The First Notes",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐⭐ Can't Beat That Stare",
            "⭐⭐⭐⭐ Because Today Is Special",
            "⭐⭐ Technical Expert",
            "⭐⭐⭐⭐ Our Sounds Combined",
            "⭐⭐⭐⭐ Important Preparations",
            "⭐⭐ Leo/need Have Fun In The Snow",
            "⭐⭐⭐⭐ Getting Closer At The School Festival",
            "⭐⭐⭐⭐ An All-Out Performance",
            "⭐⭐ Head-On Rematch",
            "⭐⭐⭐⭐ The Right Path For Me",
            "⭐⭐⭐ How Things Develop From Here",
            "⭐⭐⭐ Filled With My \"Thanks\"",
            "⭐⭐⭐⭐ An Old Wish",
            "⭐⭐ Sound & Calligraphy",
            "⭐⭐⭐⭐ Hurtful Words",
            "⭐⭐⭐ We're Doing A Debrief Right After",
            "⭐⭐⭐⭐ What Made My Sadness Go Away",
            "⭐⭐⭐⭐ Lunchtime Chat",
            "⭐⭐⭐⭐ The Answer I Found",
            "⭐⭐⭐⭐ Bonds And Grief",
            "⭐⭐ Varied Kindness",
            "⭐⭐⭐⭐ Recognizable Passion",
            "⭐⭐⭐ Lingering Melody",
            "⭐⭐ Leo/need",
            "⭐ Distant Loner",
        ];
        const MINORI_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/c/c0/Happy_Birthday%21%21_2026_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20260409150209",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Happy_Birthday%21%21_2025_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20250413150129",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2f/Happy_Birthday%21%21_2024_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20240413152651",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7d/Happy_Birthday%21%21_2023_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20230415090351",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bf/Happy_Birthday%21%21_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20220413232810",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ea/Because_I_Decided_To_Do_It%21_T.png/revision/latest/scale-to-width-down/800?cb=20261111060127",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c3/Moved_Beyond_Words_T.png/revision/latest/scale-to-width-down/800?cb=20241211030029",
            "https://static.wikia.nocookie.net/projectsekai/images/0/01/A_Brief_Parting_T.png/revision/latest/scale-to-width-down/800?cb=20260809030431",
            "https://static.wikia.nocookie.net/projectsekai/images/3/35/Adorable_Support_T.png/revision/latest/scale-to-width-down/800?cb=20260630031036",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/Fervor_Coaching%21%3F_T.png/revision/latest/scale-to-width-down/800?cb=20260517030712",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b0/Slip_Of_The_Tongue_T.png/revision/latest/scale-to-width-down/800?cb=20260310030130",
            "https://static.wikia.nocookie.net/projectsekai/images/8/81/Dance_Of_Wishes_T.png/revision/latest/scale-to-width-down/800?cb=20251231030116",
            "https://static.wikia.nocookie.net/projectsekai/images/2/29/Thinking_About_The_Day_We_Meet_Again.png/revision/latest/scale-to-width-down/800?cb=20251221171633",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7e/All-Out_Training%21_T.png/revision/latest/scale-to-width-down/800?cb=20251021060014",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e2/A_Dazzling_Idol%21_T.png/revision/latest/scale-to-width-down/800?cb=20250930030051",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0d/A_Dream_Lost_In_The_Crowds_T.png/revision/latest/scale-to-width-down/800?cb=20250808032731",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Sharing_My_Honest_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20250723031204",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a1/Debrief_Assistance_T.png/revision/latest/scale-to-width-down/800?cb=20250523030216",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Can_We_Be_Friends%3F.png/revision/latest/scale-to-width-down/800?cb=20250310060014",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cb/Game_Face_At_The_Meeting%21_T.png/revision/latest/scale-to-width-down/800?cb=20250210030025",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7f/Let%27s_Enjoy_The_Movie%21_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20250117204905",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f0/To_Sparkle_More.png/revision/latest/scale-to-width-down/800?cb=20240731071624",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4c/Watch_Me_Transform%21_T.png/revision/latest/scale-to-width-down/800?cb=20240531050532",
            "https://static.wikia.nocookie.net/projectsekai/images/2/20/All_I%27ve_Felt_T.png/revision/latest/scale-to-width-down/800?cb=20240509060114",
            "https://static.wikia.nocookie.net/projectsekai/images/5/59/All_Tuckered_Out_T.png/revision/latest/scale-to-width-down/800?cb=20240330063138",
            "https://static.wikia.nocookie.net/projectsekai/images/0/09/Look_What_Else_They_Have%21_T.png/revision/latest/scale-to-width-down/800?cb=20240229063843",
            "https://static.wikia.nocookie.net/projectsekai/images/5/56/Painful_Honesty_T.png/revision/latest/scale-to-width-down/800?cb=20240220050827",
            "https://static.wikia.nocookie.net/projectsekai/images/8/81/Each_Dream_Weaves_Another_T.png/revision/latest/scale-to-width-down/800?cb=20240102194222",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7f/Scurry%21_Dash%21_Skitter%21_T.png/revision/latest/scale-to-width-down/800?cb=20231210043857",
            "https://static.wikia.nocookie.net/projectsekai/images/8/89/Featuring_KIRIMICHAN..png/revision/latest/scale-to-width-down/800?cb=20231205040311",
            "https://static.wikia.nocookie.net/projectsekai/images/9/96/Chasing_My_Seniors.png/revision/latest/scale-to-width-down/800?cb=20231031085124",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Watching_Her_Back_T.png/revision/latest/scale-to-width-down/800?cb=20230930061929",
            "https://static.wikia.nocookie.net/projectsekai/images/6/67/Brand_New_Style_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20230930030731",
            "https://static.wikia.nocookie.net/projectsekai/images/b/ba/Synonyms_For_Tasty_T.png/revision/latest/scale-to-width-down/800?cb=20230731063859",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cd/I%27ll_Treasure_It_For_Life%21_T.png/revision/latest/scale-to-width-down/800?cb=20230620030036",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d3/Soothed_By_Friendship.png/revision/latest/scale-to-width-down/800?cb=20230421135045",
            "https://static.wikia.nocookie.net/projectsekai/images/8/84/Nom_Nom_Time%21_T.png/revision/latest/scale-to-width-down/800?cb=20230210030232",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d1/Late-Night_MC_Training_T.png/revision/latest/scale-to-width-down/800?cb=20221130065626",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/I%27m_Gonna_Lose_My_Head%21_T.png/revision/latest/scale-to-width-down/800?cb=20221031030101",
            "https://static.wikia.nocookie.net/projectsekai/images/2/25/Beyond_The_Spotlight_T.png/revision/latest/scale-to-width-down/800?cb=20221012030033",
            "https://static.wikia.nocookie.net/projectsekai/images/6/62/Smoothies_Blended_With_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20220810070314",
            "https://static.wikia.nocookie.net/projectsekai/images/6/63/Falling_With_Honor_T.png/revision/latest/scale-to-width-down/800?cb=20220630031857",
            "https://static.wikia.nocookie.net/projectsekai/images/8/87/My_First_Vocal_Range_Check%21_T.png/revision/latest/scale-to-width-down/800?cb=20220430031809",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8d/Passionate_Talk%21_T.png/revision/latest/scale-to-width-down/800?cb=20230807084736",
            "https://static.wikia.nocookie.net/projectsekai/images/1/13/Let%27s_Do_A_Fan_Meeting%21_T.png/revision/latest/scale-to-width-down/800?cb=20211210075442",
            "https://static.wikia.nocookie.net/projectsekai/images/5/53/Blessings_From_My_Friends_T.png/revision/latest/scale-to-width-down/800?cb=20211001233144",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3d/The_Hasty_Messenger.png/revision/latest/scale-to-width-down/800?cb=20210810131756",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a3/Passionate_Call%21_T.png/revision/latest/scale-to-width-down/800?cb=20210521061408",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8a/Expanding_Circle_Of_Friendship_T.png/revision/latest/scale-to-width-down/800?cb=20210403034624",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c2/For_%22Your%22_Sake_T.png/revision/latest/scale-to-width-down/800?cb=20210322060451",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2c/Positive_Flower.png/revision/latest/scale-to-width-down/800?cb=20210121084941",
            "https://static.wikia.nocookie.net/projectsekai/images/3/38/Wh-Wh-Wh-What%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20201118110315",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bd/Pre-Show_Prep_T.png/revision/latest/scale-to-width-down/800?cb=20220522155441",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a7/MORE_MORE_JUMP%21_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20220522151825",
            "https://static.wikia.nocookie.net/projectsekai/images/3/38/Aiming_To_Be_An_Idol%21.png/revision/latest/scale-to-width-down/800?cb=20230807084403",
        ];
        const MINORI_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐ Because I Decided To Do It!",
            "⭐⭐⭐⭐ Moved Beyond Words",
            "⭐⭐⭐⭐ A Brief Parting",
            "⭐⭐⭐⭐ Adorable Support",
            "⭐⭐⭐⭐ Fervor Coaching!?",
            "⭐⭐⭐⭐ Slip Of The Tongue",
            "⭐⭐⭐⭐ Dance Of Wishes",
            "⭐⭐ Thinking About The Day We Meet Again",
            "⭐⭐⭐ All-Out Training!",
            "⭐⭐⭐⭐ A Dazzling Idol!",
            "⭐⭐⭐⭐ A Dream Lost In The Crowds",
            "⭐⭐⭐⭐ Sharing My Honest Feelings",
            "⭐⭐⭐⭐ Debrief Assistance",
            "⭐⭐ Can We Be Friends?",
            "⭐⭐⭐⭐ Game Face At The Meeting!",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐ To Sparkle More",
            "⭐⭐⭐⭐ Watch Me Transform!",
            "⭐⭐⭐⭐ All I've Felt",
            "⭐⭐⭐ All Tuckered Out",
            "⭐⭐⭐ Look What Else They Have!",
            "⭐⭐⭐⭐ Painful Honesty",
            "⭐⭐⭐⭐ Each Dream Weaves Another",
            "⭐⭐⭐⭐ Scurry! Dash! Skitter!",
            "⭐⭐ Featuring KIRIMICHAN.",
            "⭐⭐ Chasing My Seniors",
            "⭐⭐⭐⭐ Watching Her Back",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐ Synonyms For Tasty",
            "⭐⭐⭐⭐ I'll Treasure It For Life!",
            "⭐⭐ Soothed By Friendship",
            "⭐⭐⭐⭐ Nom Nom Time!",
            "⭐⭐⭐ Late-Night MC Training",
            "⭐⭐⭐⭐ I'm Gonna Lose My Head!",
            "⭐⭐⭐⭐ Beyond The Spotlight",
            "⭐⭐⭐ Smoothies Blended With Feelings",
            "⭐⭐⭐⭐ Falling With Honor",
            "⭐⭐⭐⭐ My First Vocal Range Check!",
            "⭐⭐⭐⭐ Passionate Talk!",
            "⭐⭐⭐⭐ Let's Do A Fan Meeting!",
            "⭐⭐⭐⭐ Blessings From My Friends",
            "⭐⭐ The Hasty Messenger",
            "⭐⭐⭐⭐ Passionate Call!",
            "⭐⭐⭐ Expanding Circle Of Friendship",
            "⭐⭐⭐⭐ For \"Your\" Sake",
            "⭐⭐ Positive Flower",
            "⭐⭐⭐⭐ Wh-Wh-Wh-What?!",
            "⭐⭐⭐ Pre-Show Prep",
            "⭐⭐ MORE MORE JUMP!",
            "⭐ Aiming To Be An Idol!",
        ];
        const HARUKA_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/6/6c/Happy_Birthday%21%21_2026_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20261001082928",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b1/Happy_Birthday%21%21_2025_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20250930191615",
            "https://static.wikia.nocookie.net/projectsekai/images/d/dc/Happy_Birthday%21%21_2024_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20241004150010",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d4/Happy_Birthday%21%21_2023_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20231004151822",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d3/Happy_Birthday%21%21_2022_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20221005123401",
            "https://static.wikia.nocookie.net/projectsekai/images/d/df/Happy_Birthday%21%21_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20211017155419",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8d/Believing_In_My_Friends.png/revision/latest/scale-to-width-down/800?cb=20261111060122",
            "https://static.wikia.nocookie.net/projectsekai/images/6/66/With_Passion_Toward_The_Semifinals_T.png/revision/latest/scale-to-width-down/800?cb=20260809030517",
            "https://static.wikia.nocookie.net/projectsekai/images/1/17/A_Million-Pointer_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20260630031239",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f1/To_The_Light_In_The_Dark_T.png/revision/latest/scale-to-width-down/800?cb=20260418031134",
            "https://static.wikia.nocookie.net/projectsekai/images/1/14/Focused_Manga-Reading_Time_T.png/revision/latest/scale-to-width-down/800?cb=20260310064229",
            "https://static.wikia.nocookie.net/projectsekai/images/3/35/An_Unwavering_Heart_Lit_With_Passion_T.png/revision/latest/scale-to-width-down/800?cb=20251221031547",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Joint_Warm-Up.png/revision/latest/scale-to-width-down/800?cb=20251021060012",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cb/Fired_Up_In_The_Wings_T.png/revision/latest/scale-to-width-down/800?cb=20250930030041",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Brought_Together_T.png/revision/latest/scale-to-width-down/800?cb=20250808032730",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bb/Fantastic_Training_Room%21_T.png/revision/latest/scale-to-width-down/800?cb=20250723040429",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6b/Producer_Studies_T.png/revision/latest/scale-to-width-down/800?cb=20250523060042",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ae/Reality_Hits_Hard_T.png/revision/latest/scale-to-width-down/800?cb=20250210030020",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3c/MORE_MORE_HOUSE_Surprise.png/revision/latest/scale-to-width-down/800?cb=20250131060048",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b0/Let%27s_Enjoy_The_Movie%21_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20250117204905",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e6/An_Idol_To_Be_Proud_Of_T.png/revision/latest/scale-to-width-down/800?cb=20241231030146",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d3/Pouring_My_Heart_In_T.png/revision/latest/scale-to-width-down/800?cb=20241211060908",
            "https://static.wikia.nocookie.net/projectsekai/images/1/12/You_Give_Me_Wings_T.png/revision/latest/scale-to-width-down/800?cb=20240910030043",
            "https://static.wikia.nocookie.net/projectsekai/images/5/54/Cheeky_Junior%21_T.png/revision/latest/scale-to-width-down/800?cb=20240731030320",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0d/Get_Closer_%26_Work_Together_T.png/revision/latest/scale-to-width-down/800?cb=20240610060025",
            "https://static.wikia.nocookie.net/projectsekai/images/3/31/Hope_Delivered_T.png/revision/latest/scale-to-width-down/800?cb=20240509042952",
            "https://static.wikia.nocookie.net/projectsekai/images/c/ce/Older_Than_It_Looks_T.png/revision/latest/scale-to-width-down/800?cb=20240220051018",
            "https://static.wikia.nocookie.net/projectsekai/images/6/68/Dark_Colors_For_A_Mature_Look_T.png/revision/latest/scale-to-width-down/800?cb=20240131104716",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4b/Plotting_A_Surprise.png/revision/latest/scale-to-width-down/800?cb=20231210064858",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3d/Featuring_Tuxedosam.png/revision/latest/scale-to-width-down/800?cb=20231205040923",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bc/A_Lavish_Feast_T.png/revision/latest/scale-to-width-down/800?cb=20231031054928",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Brand_New_Style_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20230930030731",
            "https://static.wikia.nocookie.net/projectsekai/images/6/63/Unbeatable_Coordination%21_T.png/revision/latest/scale-to-width-down/800?cb=20230911033534",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cb/Behind_The_Surprise.png/revision/latest/scale-to-width-down/800?cb=20230620093944",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c0/Donuts_And_Memories_T.png/revision/latest/scale-to-width-down/800?cb=20230516103435",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0b/Things_May_Change_T.png/revision/latest/scale-to-width-down/800?cb=20230421030045",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c8/This_Place_I%27ve_Returned_To_T.png/revision/latest/scale-to-width-down/800?cb=20230210082557",
            "https://static.wikia.nocookie.net/projectsekai/images/5/56/The_World%27s_Best_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20221130030034",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6f/Drowning_In_Dazzlement_T.png/revision/latest/scale-to-width-down/800?cb=20230814095625",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Connect_Even_The_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20221012030020",
            "https://static.wikia.nocookie.net/projectsekai/images/0/00/Summer%21_Training_Camp%21_Swimsuit%21.png/revision/latest/scale-to-width-down/800?cb=20220810070231",
            "https://static.wikia.nocookie.net/projectsekai/images/6/65/Perfect_Premonition_T.png/revision/latest/scale-to-width-down/800?cb=20220430031731",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c2/Expressing_%22Who_We_Are%22_T.png/revision/latest/scale-to-width-down/800?cb=20230807085216",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c5/The_Future_We%27re_Wishing_For_T.png/revision/latest/scale-to-width-down/800?cb=20211231153642",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a8/Present_for_you%21.png/revision/latest/scale-to-width-down/800?cb=20211210080614",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bd/A_Street-style_Idol%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20211120062005",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ef/Together_With_Our_Little_Fans_T.png/revision/latest/scale-to-width-down/800?cb=20210810131938",
            "https://static.wikia.nocookie.net/projectsekai/images/7/73/Someday%2C_I%27ll_Deliver_T.png/revision/latest/scale-to-width-down/800?cb=20210630103507",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5e/In_The_Face_Of_%22What_I_Love%22_T.png/revision/latest/scale-to-width-down/800?cb=20210521061938",
            "https://static.wikia.nocookie.net/projectsekai/images/0/09/You_Deserve_It_T.png/revision/latest/scale-to-width-down/800?cb=20210322060544",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c8/An_Idol%27s_Duty_T.png/revision/latest/scale-to-width-down/800?cb=20210121095355",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c7/Bubbly_Blue.png/revision/latest/scale-to-width-down/800?cb=20201118125714",
            "https://static.wikia.nocookie.net/projectsekai/images/9/96/Blessings_Abound_T.png/revision/latest/scale-to-width-down/800?cb=20240810181451",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a1/The_Non-Idol_Me_T.png/revision/latest/scale-to-width-down/800?cb=20220522155711",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2c/MORE_MORE_JUMP%21_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20201108165942",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cd/Former_National_Idol.png/revision/latest/scale-to-width-down/800?cb=20230807095644",
        ];
        const HARUKA_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!! 2022",
            "🎂 Happy Birthday!!",
            "⭐⭐ Believing In My Friends",
            "⭐⭐⭐⭐ With Passion Toward The Semifinals",
            "⭐⭐⭐⭐ A Million-Pointer Smile",
            "⭐⭐⭐⭐ To The Light In The Dark",
            "⭐⭐⭐ Focused Manga-Reading Time",
            "⭐⭐⭐⭐ An Unwavering Heart Lit With Passion",
            "⭐⭐ Joint Warm-Up",
            "⭐⭐⭐⭐ Fired Up In The Wings",
            "⭐⭐⭐⭐ Brought Together",
            "⭐⭐⭐⭐ Fantastic Training Room!",
            "⭐⭐⭐ Producer Studies",
            "⭐⭐⭐⭐ Reality Hits Hard",
            "⭐⭐ MORE MORE HOUSE Surprise",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ An Idol To Be Proud Of",
            "⭐⭐⭐ Pouring My Heart In",
            "⭐⭐⭐⭐ You Give Me Wings",
            "⭐⭐⭐⭐ Cheeky Junior!",
            "⭐⭐⭐⭐ Get Closer & Work Together",
            "⭐⭐⭐⭐ Hope Delivered",
            "⭐⭐⭐⭐ Older Than It Looks",
            "⭐⭐⭐⭐ Dark Colors For A Mature Look",
            "⭐⭐ Plotting A Surprise",
            "⭐⭐ Featuring Tuxedosam",
            "⭐⭐⭐⭐ A Lavish Feast",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐⭐ Unbeatable Coordination!",
            "⭐⭐ Behind The Surprise",
            "⭐⭐⭐⭐ Donuts And Memories",
            "⭐⭐⭐⭐ Things May Change",
            "⭐⭐⭐ This Place I've Returned To",
            "⭐⭐⭐⭐ The World's Best Smile",
            "⭐⭐⭐ Drowning In Dazzlement",
            "⭐⭐⭐⭐ Connect Even The Heart",
            "⭐⭐ Summer! Training Camp! Swimsuit!",
            "⭐⭐⭐⭐ Perfect Premonition",
            "⭐⭐⭐ Expressing \"Who We Are\"",
            "⭐⭐⭐⭐ The Future We're Wishing For",
            "⭐⭐ Present For You!",
            "⭐⭐⭐⭐ A Street-style Idol?!",
            "⭐⭐⭐⭐ Together With Our Little Fans",
            "⭐⭐⭐⭐ Someday, I'll Deliver",
            "⭐⭐⭐⭐ In The Face Of \"What I Love\"",
            "⭐⭐⭐⭐ You Deserve It",
            "⭐⭐⭐ An Idol's Duty",
            "⭐⭐ Bubbly Blue",
            "⭐⭐⭐⭐ Blessings Abound",
            "⭐⭐⭐ The Non-Idol Me",
            "⭐⭐ MORE MORE JUMP!",
            "⭐ Former National Idol",
        ];
        const AIRI_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/b/bd/Happy_Birthday%21%21_2026_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20260314150922",
            "https://static.wikia.nocookie.net/projectsekai/images/7/70/Happy_Birthday%21%21_2025_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20250318150009",
            "https://static.wikia.nocookie.net/projectsekai/images/0/07/Happy_Birthday%21%21_2024_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20240318162751",
            "https://static.wikia.nocookie.net/projectsekai/images/2/27/Happy_Birthday%21%21_2023_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20251221111401",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Happy_Birthday%21%21_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20251221105837",
            "https://static.wikia.nocookie.net/projectsekai/images/7/70/Matters_That_Were_Overlooked_T.png/revision/latest/scale-to-width-down/800?cb=20261111041633",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Memories_We_Write_Together_T.png/revision/latest/scale-to-width-down/800?cb=20260930031900",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Something_That_Can_Strengthen_Your_Dreams_T.png/revision/latest/scale-to-width-down/800?cb=20260817032431",
            "https://static.wikia.nocookie.net/projectsekai/images/8/84/With_One_Approach.png/revision/latest/scale-to-width-down/800?cb=20260809060124",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cb/All-Out_Gymnastics_Sister%21_T.png/revision/latest/scale-to-width-down/800?cb=20260630061805",
            "https://static.wikia.nocookie.net/projectsekai/images/0/08/Like_A_Princess%21%3F_T.png/revision/latest/scale-to-width-down/800?cb=20260531030128",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d5/Tears_From_My_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20260310030132",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a6/Turning_Adversity_Into_Power%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221031546",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9b/A_Chilling_Prank%21_T.png/revision/latest/scale-to-width-down/800?cb=20251021031004",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ab/Special_Collab_Stream%21_T.png/revision/latest/scale-to-width-down/800?cb=20250808032732",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0e/Airi%27s_Beauty_Salon_T.png/revision/latest/scale-to-width-down/800?cb=20250723062759",
            "https://static.wikia.nocookie.net/projectsekai/images/6/65/It_Wasn%27t_Enough_T.png/revision/latest/scale-to-width-down/800?cb=20250523030148",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3d/Cat_Sister_Mischief%21_T.png/revision/latest/scale-to-width-down/800?cb=20250310030034",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7f/Cooking_Stream_Prep.png/revision/latest/scale-to-width-down/800?cb=20250210062334",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5b/Let%27s_Enjoy_The_Movie%21_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20250117204906",
            "https://static.wikia.nocookie.net/projectsekai/images/9/91/We%27re_Matching%E2%99%A5_T.png/revision/latest/scale-to-width-down/800?cb=20241231030101",
            "https://static.wikia.nocookie.net/projectsekai/images/6/63/One_Of_The_Fans.png/revision/latest/scale-to-width-down/800?cb=20241211060906",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f4/A_Song_Of_Courage_T.png/revision/latest/scale-to-width-down/800?cb=20240930030735",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a8/Shine_On_Me_T.png/revision/latest/scale-to-width-down/800?cb=20240731030122",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3f/Pro_Give_And_Take_T.png/revision/latest/scale-to-width-down/800?cb=20240610062344",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d9/An_Ordinary_Moment_T.png/revision/latest/scale-to-width-down/800?cb=20240509055802",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e9/Even_If_Just_With_Words.png/revision/latest/scale-to-width-down/800?cb=20240229063725",
            "https://static.wikia.nocookie.net/projectsekai/images/3/37/Service_With_A_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20240220085701",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fa/Featuring_My_Melody_T.png/revision/latest/scale-to-width-down/800?cb=20231205054457",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f3/Special_Free_Time_Snapshot%21_T.png/revision/latest/scale-to-width-down/800?cb=20231031085216",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c3/Brand_New_Style_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20230930030731",
            "https://static.wikia.nocookie.net/projectsekai/images/7/73/Lots_Of_Love_For_My_Junior.png/revision/latest/scale-to-width-down/800?cb=20251221111925",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0b/Happy_Snacker%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221111825",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4a/I%27m_Excited_Too.png/revision/latest/scale-to-width-down/800?cb=20251221111716",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b7/For_A_Bigger%2C_Better_Stream_T.png/revision/latest/scale-to-width-down/800?cb=20251221111640",
            "https://static.wikia.nocookie.net/projectsekai/images/d/de/Growing_Distance_T.png/revision/latest/scale-to-width-down/800?cb=20251221111515",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2e/Don%27t_Push_Yourself_T.png/revision/latest/scale-to-width-down/800?cb=20251221111310",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9a/Intro_To_Tea_Ceremony_T.png/revision/latest/scale-to-width-down/800?cb=20251221111201",
            "https://static.wikia.nocookie.net/projectsekai/images/4/48/Many_Feelings_Delivered_T.png/revision/latest/scale-to-width-down/800?cb=20251221111039",
            "https://static.wikia.nocookie.net/projectsekai/images/6/60/Solo_Show_Strategy_Meeting%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221110855",
            "https://static.wikia.nocookie.net/projectsekai/images/7/70/The_Strongest_Idol_Smile%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221110254",
            "https://static.wikia.nocookie.net/projectsekai/images/f/ff/Captivated_by_Cuteness_T.png/revision/latest/scale-to-width-down/800?cb=20251221110134",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c6/Mysterious_Heart_Witch.png/revision/latest/scale-to-width-down/800?cb=20251221105709",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1c/Baking_Sweets_in_Secret_T.png/revision/latest/scale-to-width-down/800?cb=20251221105637",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Together_With_Our_Fans%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221105527",
            "https://static.wikia.nocookie.net/projectsekai/images/2/26/Full_Power%21_Happy_Everyday%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221105439",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0a/That%27s_So_Unfair%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221105327",
            "https://static.wikia.nocookie.net/projectsekai/images/2/27/To_You_Who_Wants_To_Be_An_Idol_T.png/revision/latest/scale-to-width-down/800?cb=20251221105152",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fe/Perfect_Sweets.png/revision/latest/scale-to-width-down/800?cb=20251221105023",
            "https://static.wikia.nocookie.net/projectsekai/images/3/39/Unyielding_Indomitable_Spirit_T.png/revision/latest/scale-to-width-down/800?cb=20251221104930",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fb/What_I_Can_Do_For_Them.png/revision/latest/scale-to-width-down/800?cb=20251221104819",
            "https://static.wikia.nocookie.net/projectsekai/images/0/05/Sweet_Moment_T.png/revision/latest/scale-to-width-down/800?cb=20251221104553",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3b/Always_Looking_Ahead_T.png/revision/latest/scale-to-width-down/800?cb=20251221103434",
            "https://static.wikia.nocookie.net/projectsekai/images/2/25/Follow_Your_Dreams%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221103318",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1f/MORE_MORE_JUMP%21_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20251221103210",
            "https://static.wikia.nocookie.net/projectsekai/images/0/08/Unyielding_Idol_Spirit.png/revision/latest/scale-to-width-down/800?cb=20230807095833",
        ];
        const AIRI_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐⭐ Matters That Were Overlooked",
            "⭐⭐⭐⭐ Memories We Write Together",
            "⭐⭐⭐⭐ Something That Can Strengthen Your Dreams",
            "⭐⭐ With One Approach",
            "⭐⭐⭐ All-Out Gymnastics Sister!",
            "⭐⭐⭐⭐ Like A Princess!?",
            "⭐⭐⭐⭐ Tears From My Heart",
            "⭐⭐⭐⭐ Turning Adversity Into Power!",
            "⭐⭐⭐⭐ A Chilling Prank!",
            "⭐⭐⭐⭐ Special Collab Stream!",
            "⭐⭐⭐ Airi's Beauty Salon",
            "⭐⭐⭐⭐ It Wasn't Enough",
            "⭐⭐⭐⭐ Cat Sister Mischief!",
            "⭐⭐ Cooking Stream Prep",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ We're Matching♥",
            "⭐⭐ One Of The Fans",
            "⭐⭐⭐⭐ A Song Of Courage",
            "⭐⭐⭐⭐ Shine On Me",
            "⭐⭐⭐ Pro Give And Take",
            "⭐⭐⭐⭐ An Ordinary Moment",
            "⭐⭐ Even If Just With Words",
            "⭐⭐⭐ Service With A Smile",
            "⭐⭐⭐⭐ Featuring My Melody",
            "⭐⭐⭐⭐ Special Free Time Snapshot!",
            "⭐⭐ Brand New Style",
            "⭐⭐ Lots Of Love For My Junior",
            "⭐⭐⭐⭐ Happy Snacker!",
            "⭐⭐ I'm Excited Too",
            "⭐⭐⭐⭐ For A Bigger, Better Stream",
            "⭐⭐⭐⭐ Growing Distance",
            "⭐⭐⭐⭐ Don't Push Yourself",
            "⭐⭐⭐ Intro To Tea Ceremony",
            "⭐⭐⭐⭐ Many Feelings Delivered",
            "⭐⭐⭐⭐ Solo Show Strategy Meeting!",
            "⭐⭐⭐⭐ The Strongest Idol Smile!",
            "⭐⭐⭐ Captivated by Cuteness",
            "⭐⭐ Mysterious Heart Witch",
            "⭐⭐⭐⭐ Baking Sweets in Secret",
            "⭐⭐⭐⭐ Together With Our Fans!",
            "⭐⭐⭐⭐ Full Power! Happy Everyday!",
            "⭐⭐⭐ That's So Unfair!",
            "⭐⭐⭐⭐ To You Who Wants To Be An Idol",
            "⭐⭐ Perfect Sweets",
            "⭐⭐⭐⭐ Unyielding Indomitable Spirit",
            "⭐⭐ What I Can Do For Them",
            "⭐⭐⭐⭐ Sweet Moment",
            "⭐⭐⭐⭐ Always Looking Ahead",
            "⭐⭐⭐ Follow Your Dreams!",
            "⭐⭐ MORE MORE JUMP!",
            "⭐ Unyielding Idol Spirit",
        ];
        const SHIZUKU_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/3/38/Happy_Birthday%21%21_2026_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20261202155619",
            "https://static.wikia.nocookie.net/projectsekai/images/5/53/Happy_Birthday%21%21_2025_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20251201150926",
            "https://static.wikia.nocookie.net/projectsekai/images/3/39/Happy_Birthday%21%21_2024_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20241205150501",
            "https://static.wikia.nocookie.net/projectsekai/images/8/89/Happy_Birthday%21%21_2023_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20231205150918",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b5/Happy_Birthday%21%21_2022_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20221205151400",
            "https://static.wikia.nocookie.net/projectsekai/images/0/06/Happy_Birthday%21%21_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20211205204708",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Hugging_With_The_Tears_That_Spill_T.png/revision/latest/scale-to-width-down/800?cb=20261111041505",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b1/Romeo_to_Cinderella_%28Card%29.png/revision/latest/scale-to-width-down/800?cb=20260903060602",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6f/Determined_Brilliance_T.png/revision/latest/scale-to-width-down/800?cb=20241211030029",
            "https://static.wikia.nocookie.net/projectsekai/images/6/66/To_Respond_To_Your_Trust_T.png/revision/latest/scale-to-width-down/800?cb=20260809030455",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Helping_With_A_Wonderful_Smile.png/revision/latest/scale-to-width-down/800?cb=20260630061336",
            "https://static.wikia.nocookie.net/projectsekai/images/8/86/My_Feelings_Shown_In_One_Cut_T.png/revision/latest/scale-to-width-down/800?cb=20260608032424",
            "https://static.wikia.nocookie.net/projectsekai/images/b/ba/In_Search_of_the_Perfect_Material_T.png/revision/latest/scale-to-width-down/800?cb=20260531061817",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fc/Following_Those_Footprints_T.png/revision/latest/scale-to-width-down/800?cb=20260330040321",
            "https://static.wikia.nocookie.net/projectsekai/images/5/58/I_Can%27t_Decide%21_T.png/revision/latest/scale-to-width-down/800?cb=20260310030131",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5f/The_Moment_Has_Come_T.png/revision/latest/scale-to-width-down/800?cb=20251221171547",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0b/A_Familiar_Scene_T.png/revision/latest/scale-to-width-down/800?cb=20251021030959",
            "https://static.wikia.nocookie.net/projectsekai/images/4/46/Featuring_Furawatchi.png/revision/latest/scale-to-width-down/800?cb=20250919044154",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b9/Giving_The_Perfect_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20250808032733",
            "https://static.wikia.nocookie.net/projectsekai/images/7/71/A_Comforting_Breakfast_T.png/revision/latest/scale-to-width-down/800?cb=20250723040604",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7f/Calm_For_The_Hard_Workers.png/revision/latest/scale-to-width-down/800?cb=20250523060040",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d2/Trial_Skin_Care_Routine_T.png/revision/latest/scale-to-width-down/800?cb=20250210062454",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cf/Enamored_Of_Flower_Stitches_T.png/revision/latest/scale-to-width-down/800?cb=20250131030350",
            "https://static.wikia.nocookie.net/projectsekai/images/7/76/Let%27s_Enjoy_The_Movie%21_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20250117204908",
            "https://static.wikia.nocookie.net/projectsekai/images/5/54/A_Blissful_Moment_With_You_T.png/revision/latest/scale-to-width-down/800?cb=20241110030520",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8c/Careful_Stitching_T.png/revision/latest/scale-to-width-down/800?cb=20240831061642",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f6/A_Special_Spell_T.png/revision/latest/scale-to-width-down/800?cb=20240731030440",
            "https://static.wikia.nocookie.net/projectsekai/images/1/14/Cooking_To_Give_You_Energy%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20240610060239",
            "https://static.wikia.nocookie.net/projectsekai/images/4/42/Reaching_Out_To_Something_T.png/revision/latest/scale-to-width-down/800?cb=20240509043857",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f8/Fun_With_Layout_Planning.png/revision/latest/scale-to-width-down/800?cb=20240220085549",
            "https://static.wikia.nocookie.net/projectsekai/images/7/71/Butterflies_Not_To_Forget_T.png/revision/latest/scale-to-width-down/800?cb=20240102194418",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8d/Featuring_WISH_ME_MELL.png/revision/latest/scale-to-width-down/800?cb=20231205041324",
            "https://static.wikia.nocookie.net/projectsekai/images/6/63/By_The_Hand%2C_To_A_Dream_T.png/revision/latest/scale-to-width-down/800?cb=20231031085308",
            "https://static.wikia.nocookie.net/projectsekai/images/4/47/Brand_New_Style_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20230930030731",
            "https://static.wikia.nocookie.net/projectsekai/images/c/ca/Unseasonable_Snowfall_T.png/revision/latest/scale-to-width-down/800?cb=20230630030057",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0a/Lunch_Break_Study_Session_T.png/revision/latest/scale-to-width-down/800?cb=20230620093909",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f1/Energetic_On_Location%21_T.png/revision/latest/scale-to-width-down/800?cb=20230421030034",
            "https://static.wikia.nocookie.net/projectsekai/images/2/22/Graduating_To_Independence_T.png/revision/latest/scale-to-width-down/800?cb=20230210030243",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fb/Make_Every_Shot_Count_T.png/revision/latest/scale-to-width-down/800?cb=20221221030017",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4f/Focusing_On_What_Lies_Ahead.png/revision/latest/scale-to-width-down/800?cb=20221130070038",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d6/Excited_Unboxing%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20221015193955",
            "https://static.wikia.nocookie.net/projectsekai/images/1/10/Relaxing_With_Manjus%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20220930030927",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9c/Did_It_Fall_Over%3F_T.png/revision/latest/scale-to-width-down/800?cb=20220810030257",
            "https://static.wikia.nocookie.net/projectsekai/images/6/63/Keeping_You_From_Falling_T.png/revision/latest/scale-to-width-down/800?cb=20220531030757",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8b/Completion_Report%21.png/revision/latest/scale-to-width-down/800?cb=20220430142559",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d5/Feels_Like_Magic_T.png/revision/latest/scale-to-width-down/800?cb=20230807085430",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e5/Lady_Valentine.png/revision/latest/scale-to-width-down/800?cb=20220131151218",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e2/Have_A_Homemade_Rice_Ball_%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20211210075725",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8e/A_Night_Date_At_PXL.png/revision/latest/scale-to-width-down/800?cb=20211120062245",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e0/The_Same_Dango_As_That_Day_T.png/revision/latest/scale-to-width-down/800?cb=20210831124818",
            "https://static.wikia.nocookie.net/projectsekai/images/6/67/Secret_Negotiation_T.png/revision/latest/scale-to-width-down/800?cb=20210810131854",
            "https://static.wikia.nocookie.net/projectsekai/images/7/79/An_Invitation_To_Relax_T.png/revision/latest/scale-to-width-down/800?cb=20210521061516",
            "https://static.wikia.nocookie.net/projectsekai/images/6/67/Meeoow~%3F_T.png/revision/latest/scale-to-width-down/800?cb=20210322060534",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3e/I%27m_Not_Just_Anyone%2C_I%27m_%22Me%22_T.png/revision/latest/scale-to-width-down/800?cb=20210121093417",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c3/What_I_Want_To_Become_T.png/revision/latest/scale-to-width-down/800?cb=20201118103533",
            "https://static.wikia.nocookie.net/projectsekai/images/0/05/On_A_Flashy_Stage_T.png/revision/latest/scale-to-width-down/800?cb=20220522155914",
            "https://static.wikia.nocookie.net/projectsekai/images/3/35/MORE_MORE_JUMP%21_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20220522152721",
            "https://static.wikia.nocookie.net/projectsekai/images/5/51/Beautiful_Active_Idol.png/revision/latest/scale-to-width-down/800?cb=20230807091833",
        ];
        const SHIZUKU_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!! 2022",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐⭐ Hugging With The Tears That Spill",
            "⭐⭐⭐⭐ Romeo to Cinderella (Card)",
            "⭐⭐⭐⭐ Determined Brilliance",
            "⭐⭐⭐⭐ To Respond To Your Trust",
            "⭐⭐ Helping With A Wonderful Smile",
            "⭐⭐⭐⭐ My Feelings Shown In One Cut",
            "⭐⭐⭐ In Search of the Perfect Material",
            "⭐⭐⭐⭐ Following Those Footprints",
            "⭐⭐⭐⭐ I Can't Decide!",
            "⭐⭐⭐ The Moment Has Come",
            "⭐⭐⭐⭐ A Familiar Scene",
            "⭐⭐ Featuring Furawatchi",
            "⭐⭐⭐⭐ Giving The Perfect Smile",
            "⭐⭐⭐⭐ A Comforting Breakfast",
            "⭐⭐ Calm For The Hard Workers",
            "⭐⭐⭐ Trial Skin Care Routine",
            "⭐⭐⭐⭐ Enamored Of Flower Stitches",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ A Blissful Moment With You",
            "⭐⭐⭐ Careful Stitching",
            "⭐⭐⭐⭐ A Special Spell",
            "⭐⭐⭐⭐ Cooking To Give You Energy♪",
            "⭐⭐⭐⭐ Reaching Out To Something",
            "⭐⭐ Fun With Layout Planning",
            "⭐⭐⭐⭐ Butterflies Not To Forget",
            "⭐⭐ Featuring WISH ME MELL",
            "⭐⭐⭐⭐ By The Hand, To A Dream",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐⭐ Unseasonable Snowfall",
            "⭐⭐⭐ Lunch Break Study Session",
            "⭐⭐⭐⭐ Energetic On Location!",
            "⭐⭐⭐⭐ Graduating To Independence",
            "⭐⭐⭐⭐ Make Every Shot Count",
            "⭐⭐ Focusing On What Lies Ahead",
            "⭐⭐⭐ Excited Unboxing♪",
            "⭐⭐⭐⭐ Relaxing With Manjus♪",
            "⭐⭐⭐⭐ Did It Fall Over?",
            "⭐⭐⭐⭐ Keeping You From Falling",
            "⭐⭐ Completion Report!",
            "⭐⭐⭐⭐ Feels Like Magic",
            "⭐⭐ Lady Valentine",
            "⭐⭐⭐⭐ Have A Homemade Rice Ball ♪",
            "⭐⭐ A Night Date At PXL",
            "⭐⭐⭐⭐ The Same Dango As That Day",
            "⭐⭐⭐ Secret Negotiation",
            "⭐⭐⭐⭐ An Invitation To Relax",
            "⭐⭐⭐⭐ Meeoow~?",
            "⭐⭐⭐⭐ I'm Not Just Anyone, I'm \"Me\"",
            "⭐⭐⭐ What I Want To Become",
            "⭐⭐⭐ On A Flashy Stage",
            "⭐⭐ MORE MORE JUMP!",
            "⭐ Beautiful Active Idol",
        ];
        const KOHANE_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/f/fb/Happy_Birthday%21%21_2026_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20260226004331",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ef/Happy_Birthday%21%21_2025_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20250301150608",
            "https://static.wikia.nocookie.net/projectsekai/images/2/22/Happy_Birthday%21%21_2024_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20240301151525",
            "https://static.wikia.nocookie.net/projectsekai/images/0/03/Happy_Birthday%21%21_2023_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20230301153920",
            "https://static.wikia.nocookie.net/projectsekai/images/9/94/Happy_Birthday%21%21_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20220302005238",
            "https://static.wikia.nocookie.net/projectsekai/images/9/91/A_Reliable_Ally.png/revision/latest/scale-to-width-down/800?cb=20261130061639",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bb/Jumping_Towards_Great_Feats_T.png/revision/latest/scale-to-width-down/800?cb=20260930031745",
            "https://static.wikia.nocookie.net/projectsekai/images/5/59/My_Favorite_Photo.png/revision/latest/scale-to-width-down/800?cb=20260906060630",
            "https://static.wikia.nocookie.net/projectsekai/images/3/31/A_Song_That_Reaches_Your_Inner_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20260608032558",
            "https://static.wikia.nocookie.net/projectsekai/images/8/85/An_Unknown_Gaze_T.png/revision/latest/scale-to-width-down/800?cb=20260508034735",
            "https://static.wikia.nocookie.net/projectsekai/images/6/61/Polishing_Song_Lyrics_T.png/revision/latest/scale-to-width-down/800?cb=20260409060248",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f2/Curiosity_In_The_Dark_Garden_T.png/revision/latest/scale-to-width-down/800?cb=20260228030818",
            "https://static.wikia.nocookie.net/projectsekai/images/9/94/Looking_Forward_To_The_Reunion.png/revision/latest/scale-to-width-down/800?cb=20260121060126",
            "https://static.wikia.nocookie.net/projectsekai/images/1/17/Memories_Of_The_Oni.png/revision/latest/scale-to-width-down/800?cb=20251231060014",
            "https://static.wikia.nocookie.net/projectsekai/images/d/dc/A_Thrilling_Chase_T.png/revision/latest/scale-to-width-down/800?cb=20251210030055",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f7/Diligent_Preparations_T.png/revision/latest/scale-to-width-down/800?cb=20261028185540",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2c/A_Sweet_Moment_T.png/revision/latest/scale-to-width-down/800?cb=20250919040523",
            "https://static.wikia.nocookie.net/projectsekai/images/5/59/To_Future_Me_T.png/revision/latest/scale-to-width-down/800?cb=20250731102510",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4f/Lasting_Heat_T.png/revision/latest/scale-to-width-down/800?cb=20250531030123",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c2/Smile_Hued_By_Dusk_T.png/revision/latest/scale-to-width-down/800?cb=20250408030453",
            "https://static.wikia.nocookie.net/projectsekai/images/5/57/American_Style%3F_T.png/revision/latest/scale-to-width-down/800?cb=20250121060022",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b3/Let%27s_Enjoy_The_Movie%21_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20250117204908",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f3/The_Biggest_Bite_I_Can_Muster_T.png/revision/latest/scale-to-width-down/800?cb=20250111035437",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/Can%27t_Wait_For_The_Show_T.png/revision/latest/scale-to-width-down/800?cb=20241221030148",
            "https://static.wikia.nocookie.net/projectsekai/images/8/81/To_Be_Worthy_T.png/revision/latest/scale-to-width-down/800?cb=20241021030146",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f0/A_Heart-Pounding_World_T.png/revision/latest/scale-to-width-down/800?cb=20240630030153",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cd/Accepting_It_All_T.png/revision/latest/scale-to-width-down/800?cb=20240430074529",
            "https://static.wikia.nocookie.net/projectsekai/images/8/84/I%27ll_Tell_You_Lots%21.png/revision/latest/scale-to-width-down/800?cb=20240322061903",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f5/Getting_Her_The_Best_Chocolate_T.png/revision/latest/scale-to-width-down/800?cb=20240131104626",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f5/Into_An_Exciting_Future_T.png/revision/latest/scale-to-width-down/800?cb=20240109064457",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4c/Featuring_COROCOROKURIRIN.png/revision/latest/scale-to-width-down/800?cb=20231205041459",
            "https://static.wikia.nocookie.net/projectsekai/images/3/36/Trying_To_Stay_Awake_T.png/revision/latest/scale-to-width-down/800?cb=20231012084904",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0a/For_A_New_Dawn_T.png/revision/latest/scale-to-width-down/800?cb=20230930062602",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c7/Brand_New_Style_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20230930030731",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9f/In_My_Own_Words_T.png/revision/latest/scale-to-width-down/800?cb=20230810030204",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c4/Kaleidoscopic_Steps_T.png/revision/latest/scale-to-width-down/800?cb=20230630030028",
            "https://static.wikia.nocookie.net/projectsekai/images/4/45/Our_Last_Practice.png/revision/latest/scale-to-width-down/800?cb=20230610075733",
            "https://static.wikia.nocookie.net/projectsekai/images/9/94/After_The_Climax_T.png/revision/latest/scale-to-width-down/800?cb=20230219033012",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6a/Countdown_to_Christmas%21_T.png/revision/latest/scale-to-width-down/800?cb=20221211060819",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d2/I%27ll_Protect_You_T.png/revision/latest/scale-to-width-down/800?cb=20221031030307",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5a/Midnight_Making_T.png/revision/latest/scale-to-width-down/800?cb=20220920031937",
            "https://static.wikia.nocookie.net/projectsekai/images/5/59/Lemonade_Break_%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20220711051927",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d1/Pretty_Bridesmaid.png/revision/latest/scale-to-width-down/800?cb=20220531072430",
            "https://static.wikia.nocookie.net/projectsekai/images/2/28/I_Got_Praised_%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20220520030657",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1f/The_%22Legend%22_We_Came_to_Know_T.png/revision/latest/scale-to-width-down/800?cb=20220329203023",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ae/With_The_First_Sunrise_At_My_Back_T.png/revision/latest/scale-to-width-down/800?cb=20211231153626",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Warm_Camping_Style.png/revision/latest/scale-to-width-down/800?cb=20211220151711",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f7/A_Secret_Between_Us_T.png/revision/latest/scale-to-width-down/800?cb=20211120061614",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b2/Emu_Style%3F_The_Art_Of_Dancing%21_T.png/revision/latest/scale-to-width-down/800?cb=20211001233624",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e5/Sea_Glass_Full_Of_Feelings.png/revision/latest/scale-to-width-down/800?cb=20210731065458",
            "https://static.wikia.nocookie.net/projectsekai/images/4/45/Awakening_My_Inner_Strength_T.png/revision/latest/scale-to-width-down/800?cb=20210709083422",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7e/Wanting_To_Grow_Together_T.png/revision/latest/scale-to-width-down/800?cb=20210430133917",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5a/Chasing_After_Everyone_T.png/revision/latest/scale-to-width-down/800?cb=20210403032804",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ef/Gloomy_Night_T.png/revision/latest/scale-to-width-down/800?cb=20210129131602",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2f/Once_More%2C_Together_T.png/revision/latest/scale-to-width-down/800?cb=20201130053127",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fd/A_Quick_Breather_T.png/revision/latest/scale-to-width-down/800?cb=20240127050653",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f6/Vivid_BAD_SQUAD_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20220522152750",
            "https://static.wikia.nocookie.net/projectsekai/images/1/11/Tiny_Timid_Creature.png/revision/latest/scale-to-width-down/800?cb=20230807082229",
        ];
        const KOHANE_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐ A Reliable Ally",
            "⭐⭐⭐⭐ Jumping Towards Great Feats",
            "⭐⭐ My Favorite Photo",
            "⭐⭐⭐⭐ A Song That Reaches Your Inner Heart",
            "⭐⭐⭐⭐ An Unknown Gaze",
            "⭐⭐⭐ Polishing Song Lyrics",
            "⭐⭐⭐⭐ Curiosity In The Dark Garden",
            "⭐⭐ Looking Forward To The Reunion",
            "⭐⭐ Memories Of The Oni",
            "⭐⭐⭐⭐ A Thrilling Chase",
            "⭐⭐⭐⭐ Diligent Preparations",
            "⭐⭐⭐⭐ A Sweet Moment",
            "⭐⭐⭐ To Future Me",
            "⭐⭐⭐⭐ Lasting Heat",
            "⭐⭐⭐⭐ Smile Hued By Dusk",
            "⭐⭐⭐ American Style?",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ The Biggest Bite I Can Muster",
            "⭐⭐⭐⭐ Can't Wait For The Show",
            "⭐⭐⭐⭐ To Be Worthy",
            "⭐⭐⭐⭐ A Heart-Pounding World",
            "⭐⭐⭐⭐ Accepting It All",
            "⭐⭐ I'll Tell You Lots!",
            "⭐⭐⭐⭐ Getting Her The Best Chocolate",
            "⭐⭐⭐⭐ Into An Exciting Future",
            "⭐⭐ Featuring COROCOROKURIRIN",
            "⭐⭐⭐⭐ Trying To Stay Awake",
            "⭐⭐⭐ For A New Dawn",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐⭐ In My Own Words",
            "⭐⭐⭐⭐ Kaleidoscopic Steps",
            "⭐⭐ Our Last Practice",
            "⭐⭐⭐⭐ After The Climax",
            "⭐⭐⭐ Countdown to Christmas!",
            "⭐⭐⭐⭐ I'll Protect You",
            "⭐⭐⭐⭐ Midnight Making",
            "⭐⭐⭐ Lemonade Break ♪",
            "⭐⭐ Pretty Bridesmaid",
            "⭐⭐⭐⭐ I Got Praised ♪",
            "⭐⭐⭐⭐ The \"Legend\" We Came to Know",
            "⭐⭐⭐⭐ With The First Sunrise At My Back",
            "⭐⭐ Warm Camping Style",
            "⭐⭐⭐⭐ A Secret Between Us",
            "⭐⭐⭐⭐ Emu Style? The Art Of Dancing!",
            "⭐⭐ Sea Glass Full Of Feelings",
            "⭐⭐⭐⭐ Awakening My Inner Strength",
            "⭐⭐⭐ Wanting To Grow Together",
            "⭐⭐⭐⭐ Chasing After Everyone",
            "⭐⭐⭐ Gloomy Night",
            "⭐⭐⭐⭐ Once More, Together",
            "⭐⭐⭐ A Quick Breather",
            "⭐⭐ Vivid BAD SQUAD",
            "⭐ Tiny Timid Creature",
        ];
        const AN_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/e/ec/Happy_Birthday%21%21_2026_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20260721150316",
            "https://static.wikia.nocookie.net/projectsekai/images/8/83/Happy_Birthday%21%21_2025_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20250725194454",
            "https://static.wikia.nocookie.net/projectsekai/images/9/96/Happy_Birthday%21%21_2024_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20240725160147",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Happy_Birthday%21%21_2023_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20230726102619",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2b/Happy_Birthday%21%21_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20220725173942",
            "https://static.wikia.nocookie.net/projectsekai/images/f/ff/Can%27t_Focus_On_Lessons_T.png/revision/latest/scale-to-width-down/800?cb=20261130030245",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bf/Communicating_Through_Origami%21_T.png/revision/latest/scale-to-width-down/800?cb=20260906060211",
            "https://static.wikia.nocookie.net/projectsekai/images/d/df/Pa%E2%85%A2.SENSATION_%28Card%29.png/revision/latest/scale-to-width-down/800?cb=20260903060618",
            "https://static.wikia.nocookie.net/projectsekai/images/7/77/Our_First_Setback_T.png/revision/latest/scale-to-width-down/800?cb=20260517030850",
            "https://static.wikia.nocookie.net/projectsekai/images/4/47/How_Many_Meters_Is_It%21%3F_T.png/revision/latest/scale-to-width-down/800?cb=20260508061617",
            "https://static.wikia.nocookie.net/projectsekai/images/0/06/Caught_A_Glimpse_Of_Fangs_T.png/revision/latest/scale-to-width-down/800?cb=20260409030222",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2f/The_Image_In_The_Photo_Frame_T.png/revision/latest/scale-to-width-down/800?cb=20260121044039",
            "https://static.wikia.nocookie.net/projectsekai/images/1/13/Calling_For_Advice_T.png/revision/latest/scale-to-width-down/800?cb=20261028190331",
            "https://static.wikia.nocookie.net/projectsekai/images/a/af/Savoring_This_Moment_T.png/revision/latest/scale-to-width-down/800?cb=20250930030029",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1e/Featuring_Melodytchi.png/revision/latest/scale-to-width-down/800?cb=20250919044156",
            "https://static.wikia.nocookie.net/projectsekai/images/9/91/Waving_With_A_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20250731030103",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Excited_%26_Anxious.png/revision/latest/scale-to-width-down/800?cb=20250531060124",
            "https://static.wikia.nocookie.net/projectsekai/images/6/65/Acknowledging_That_Pain_T.png/revision/latest/scale-to-width-down/800?cb=20250408030505",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a4/Let%27s_Enjoy_The_Movie%21_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20250117204908",
            "https://static.wikia.nocookie.net/projectsekai/images/3/34/The_Guy_Behind_Our_Troubles.png/revision/latest/scale-to-width-down/800?cb=20250111060017",
            "https://static.wikia.nocookie.net/projectsekai/images/2/24/Those_Precious_To_Me_T.png/revision/latest/scale-to-width-down/800?cb=20241231030147",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4a/Gotta_Be_An_English_Master%21_T.png/revision/latest/scale-to-width-down/800?cb=20241021030224",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fa/Have_No_Regrets.png/revision/latest/scale-to-width-down/800?cb=20240910061212",
            "https://static.wikia.nocookie.net/projectsekai/images/1/10/Don%27t_Forget_The_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20240809030938",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c2/What_I_Want_To_Tell_You_T.png/revision/latest/scale-to-width-down/800?cb=20240630085739",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e2/The_Time_Has_Come_T.png/revision/latest/scale-to-width-down/800?cb=20240430074120",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0f/Swaying_On_The_Road_At_Dusk_T.png/revision/latest/scale-to-width-down/800?cb=20240322052726",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3e/Where_They_Couldn%27t_Go_T.png/revision/latest/scale-to-width-down/800?cb=20240109064531",
            "https://static.wikia.nocookie.net/projectsekai/images/a/af/Featuring_LLOROMANNIC.png/revision/latest/scale-to-width-down/800?cb=20231205041607",
            "https://static.wikia.nocookie.net/projectsekai/images/3/34/Assistant_Screenwriter_T.png/revision/latest/scale-to-width-down/800?cb=20231130084825",
            "https://static.wikia.nocookie.net/projectsekai/images/4/47/Hop_In%21.png/revision/latest/scale-to-width-down/800?cb=20231012090856",
            "https://static.wikia.nocookie.net/projectsekai/images/6/67/Brand_New_Style_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20230930030731",
            "https://static.wikia.nocookie.net/projectsekai/images/8/82/Perfect_Score%2C_Perfect_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20230920034353",
            "https://static.wikia.nocookie.net/projectsekai/images/6/67/Once_In_A_While_T.png/revision/latest/scale-to-width-down/800?cb=20230810145558",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a5/When_The_Floodgates_Open_T.png/revision/latest/scale-to-width-down/800?cb=20230610030053",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ea/Meeting_On_An_Errand_T.png/revision/latest/scale-to-width-down/800?cb=20230330045327",
            "https://static.wikia.nocookie.net/projectsekai/images/5/52/Look_Up_To_An_Incredible_Sight_T.png/revision/latest/scale-to-width-down/800?cb=20230219033012",
            "https://static.wikia.nocookie.net/projectsekai/images/d/db/Light_Up_The_Slopes_T.png/revision/latest/scale-to-width-down/800?cb=20221231030049",
            "https://static.wikia.nocookie.net/projectsekai/images/4/47/Limited_Menu_Survey%21.png/revision/latest/scale-to-width-down/800?cb=20221211061131",
            "https://static.wikia.nocookie.net/projectsekai/images/6/65/Nuanced_Language_T.png/revision/latest/scale-to-width-down/800?cb=20220920032339",
            "https://static.wikia.nocookie.net/projectsekai/images/0/01/Gentle_Memories_T.png/revision/latest/scale-to-width-down/800?cb=20220711052010",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8b/Dressed_In_Pure_White_T.png/revision/latest/scale-to-width-down/800?cb=20220531030734",
            "https://static.wikia.nocookie.net/projectsekai/images/9/96/A_Bit_Of_Frustration.png/revision/latest/scale-to-width-down/800?cb=20220520071431",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7e/Past_Excitement_T.png/revision/latest/scale-to-width-down/800?cb=20220330144843",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6a/We%27re_About_To_Open%21_T.png/revision/latest/scale-to-width-down/800?cb=20220329202800",
            "https://static.wikia.nocookie.net/projectsekai/images/e/eb/BBQ_With_Everyone%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20211220152346",
            "https://static.wikia.nocookie.net/projectsekai/images/6/67/Peak_Excitement%21_T.png/revision/latest/scale-to-width-down/800?cb=20211120062146",
            "https://static.wikia.nocookie.net/projectsekai/images/b/ba/Over_The_Fence_T.png/revision/latest/scale-to-width-down/800?cb=20211011082401",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d2/Words_For_My_Partner_T.png/revision/latest/scale-to-width-down/800?cb=20210709084833",
            "https://static.wikia.nocookie.net/projectsekai/images/b/ba/Last-Minute_Dancer.png/revision/latest/scale-to-width-down/800?cb=20210531075627",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e5/Because_We%27re_Teammates_T.png/revision/latest/scale-to-width-down/800?cb=20210430133908",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6e/Intimate_Feeling_T.png/revision/latest/scale-to-width-down/800?cb=20210130125731",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9d/Despite_Being_Partners_T.png/revision/latest/scale-to-width-down/800?cb=20201130060034",
            "https://static.wikia.nocookie.net/projectsekai/images/3/35/Top-Notch_Server%21_T.png/revision/latest/scale-to-width-down/800?cb=20220522160215",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8e/Vivid_BAD_SQUAD_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20220522152816",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ed/Charismatic_Singer.png/revision/latest/scale-to-width-down/800?cb=20230807095943",
        ];
        const AN_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐⭐ Can't Focus On Lessons",
            "⭐⭐⭐ Communicating Through Origami!",
            "⭐⭐⭐⭐ PaⅢ.SENSATION (Card)",
            "⭐⭐⭐⭐ Our First Setback",
            "⭐⭐⭐ How Many Meters Is It!?",
            "⭐⭐⭐⭐ Caught A Glimpse Of Fangs",
            "⭐⭐⭐⭐ The Image In The Photo Frame",
            "⭐⭐⭐⭐ Calling For Advice",
            "⭐⭐⭐⭐ Savoring This Moment",
            "⭐⭐ Featuring Melodytchi",
            "⭐⭐⭐⭐ Waving With A Smile",
            "⭐⭐ Excited & Anxious",
            "⭐⭐⭐⭐ Acknowledging That Pain",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐ The Guy Behind Our Troubles",
            "⭐⭐⭐⭐ Those Precious To Me",
            "⭐⭐⭐⭐ Gotta Be An English Master!",
            "⭐⭐ Have No Regrets",
            "⭐⭐⭐⭐ Don't Forget The Smile",
            "⭐⭐⭐ What I Want To Tell You",
            "⭐⭐⭐⭐ The Time Has Come",
            "⭐⭐⭐⭐ Swaying On The Road At Dusk",
            "⭐⭐⭐⭐ Where They Couldn't Go",
            "⭐⭐ Featuring LLOROMANNIC",
            "⭐⭐⭐ Assistant Screenwriter",
            "⭐⭐ Hop In!",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐⭐ Perfect Score, Perfect Smile",
            "⭐⭐⭐ Once In A While",
            "⭐⭐⭐⭐ When The Floodgates Open",
            "⭐⭐⭐⭐ Meeting On An Errand",
            "⭐⭐⭐⭐ Look Up To An Incredible Sight",
            "⭐⭐⭐⭐ Light Up The Slopes",
            "⭐⭐ Limited Menu Survey!",
            "⭐⭐⭐ Nuanced Language",
            "⭐⭐⭐⭐ Gentle Memories",
            "⭐⭐⭐⭐ Dressed In Pure White",
            "⭐⭐ A Bit Of Frustration",
            "⭐⭐⭐⭐ Past Excitement",
            "⭐⭐⭐ We're About To Open!",
            "⭐⭐⭐⭐ BBQ With Everyone♪",
            "⭐⭐⭐ Peak Excitement!",
            "⭐⭐⭐⭐ Over The Fence",
            "⭐⭐⭐⭐ Words For My Partner",
            "⭐⭐ Last-Minute Dancer",
            "⭐⭐⭐⭐ Because We're Teammates",
            "⭐⭐⭐⭐ Intimate Feeling",
            "⭐⭐⭐⭐ Despite Being Partners",
            "⭐⭐⭐ Top-Notch Server!",
            "⭐⭐ Vivid BAD SQUAD",
            "⭐ Charismatic Singer",
        ];
        const AKITO_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/5/51/Happy_Birthday%21%21_2026_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20261107162117",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0b/Happy_Birthday%21%21_2025_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20251107150459",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b7/Happy_Birthday%21%21_2024_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20241111150004",
            "https://static.wikia.nocookie.net/projectsekai/images/c/ca/Happy_Birthday%21%21_2023_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20231111192802",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3e/Happy_Birthday%21%21_2022_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20221111152749",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ee/Happy_Birthday%21%21_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20211120112712",
            "https://static.wikia.nocookie.net/projectsekai/images/3/32/Provocation_Should_Be_Met_With_Provocation_T.png/revision/latest/scale-to-width-down/800?cb=20261130030322",
            "https://static.wikia.nocookie.net/projectsekai/images/9/95/Scattered_Ripples_T.png/revision/latest/scale-to-width-down/800?cb=20260906031147",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f7/Words_That_Hit_My_Back_T.png/revision/latest/scale-to-width-down/800?cb=20260817032404",
            "https://static.wikia.nocookie.net/projectsekai/images/5/51/Did_You_Even_Hear_Me%3F_T.png/revision/latest/scale-to-width-down/800?cb=20260508034911",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d6/To_Go_Beyond_This_Wall_T.png/revision/latest/scale-to-width-down/800?cb=20260409030441",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0b/Troublesome_Adventure_T.png/revision/latest/scale-to-width-down/800?cb=20260131032608",
            "https://static.wikia.nocookie.net/projectsekai/images/4/47/If_You_Can%27t_Give_Up%2C_Let%27s_Do_It_Together_T.png/revision/latest/scale-to-width-down/800?cb=20260121060129",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d2/Wielding_My_Arsenal_T.png/revision/latest/scale-to-width-down/800?cb=20261028184133",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Unfaltering_Footsteps_T.png/revision/latest/scale-to-width-down/800?cb=20250930030100",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3c/Return_To_Regular_Life.png/revision/latest/scale-to-width-down/800?cb=20250731102507",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e8/The_World_In_My_Eyes_T.png/revision/latest/scale-to-width-down/800?cb=20250531060049",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bc/Words_I_Never_Thought_I%27d_Hear_T.png/revision/latest/scale-to-width-down/800?cb=20250408030517",
            "https://static.wikia.nocookie.net/projectsekai/images/9/99/Two_Hearts%27_Resonant_Roar_T.png/revision/latest/scale-to-width-down/800?cb=20250215060037",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b5/Let%27s_Enjoy_The_Movie%21_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20250117204908",
            "https://static.wikia.nocookie.net/projectsekai/images/3/36/The_View_From_Up_Above_T.png/revision/latest/scale-to-width-down/800?cb=20250111060019",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1c/Unexpected_Farewell_Gift_T.png/revision/latest/scale-to-width-down/800?cb=20241231030101",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4b/White-Hot_Snowball_Fight%21_T.png/revision/latest/scale-to-width-down/800?cb=20241221111417",
            "https://static.wikia.nocookie.net/projectsekai/images/d/dd/Burnout_T.png/revision/latest/scale-to-width-down/800?cb=20241021030119",
            "https://static.wikia.nocookie.net/projectsekai/images/8/82/Post-Competition_Feast_T.png/revision/latest/scale-to-width-down/800?cb=20240910030303",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bb/Huddle_Of_Resolve_T.png/revision/latest/scale-to-width-down/800?cb=20240630030219",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cf/I_Won%27t_Miss_It_Next_Time.png/revision/latest/scale-to-width-down/800?cb=20240430091154",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b7/Tag_Terror_T.png/revision/latest/scale-to-width-down/800?cb=20240330041726",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f7/Unyielding_Resolve_T.png/revision/latest/scale-to-width-down/800?cb=20240109064604",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4b/Featuring_BAD_BADTZ-MARU.png/revision/latest/scale-to-width-down/800?cb=20231205042922",
            "https://static.wikia.nocookie.net/projectsekai/images/7/79/Committed_Actor_T.png/revision/latest/scale-to-width-down/800?cb=20231130081002",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ef/Flame_Passed_On_T.png/revision/latest/scale-to-width-down/800?cb=20231012080858",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b7/Brand_New_Style_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20230930030730",
            "https://static.wikia.nocookie.net/projectsekai/images/8/82/Late-Night_Learner.png/revision/latest/scale-to-width-down/800?cb=20230920062527",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9e/Outfit_Assembler%21_T.png/revision/latest/scale-to-width-down/800?cb=20230810030133",
            "https://static.wikia.nocookie.net/projectsekai/images/5/52/Thirsting_Wanderer_T.png/revision/latest/scale-to-width-down/800?cb=20230630030014",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ef/No_Way_Out_In_Sight_T.png/revision/latest/scale-to-width-down/800?cb=20230610075617",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ad/Strategy_Meeting_With_Cheesecake_T.png/revision/latest/scale-to-width-down/800?cb=20230219033011",
            "https://static.wikia.nocookie.net/projectsekai/images/5/54/It%27s_About_The_Journey.png/revision/latest/scale-to-width-down/800?cb=20221231071402",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cb/The_Reason_For_His_Words_T.png/revision/latest/scale-to-width-down/800?cb=20221211030052",
            "https://static.wikia.nocookie.net/projectsekai/images/d/db/Those_Wild_Cheers_T.png/revision/latest/scale-to-width-down/800?cb=20220930030116",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3b/How_We_Each_Spend_Our_Days_Off.png/revision/latest/scale-to-width-down/800?cb=20220920032212",
            "https://static.wikia.nocookie.net/projectsekai/images/7/77/With_The_Plushies_T.png/revision/latest/scale-to-width-down/800?cb=20220731034119",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8e/One-Act_Morning_Practice_T.png/revision/latest/scale-to-width-down/800?cb=20220711052057",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4d/Newfound_Enthusiasm_T.png/revision/latest/scale-to-width-down/800?cb=20220520030330",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7c/There%E2%80%99s_No_Time_To_Lose%21_T.png/revision/latest/scale-to-width-down/800?cb=20220510042803",
            "https://static.wikia.nocookie.net/projectsekai/images/9/97/No_Compromises_When_Making_Chocolates_T.png/revision/latest/scale-to-width-down/800?cb=20230807074729",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a4/Towards_Legend.png/revision/latest/scale-to-width-down/800?cb=20230807072532",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a2/A_Winter_Evening_Chat_T.png/revision/latest/scale-to-width-down/800?cb=20211220152241",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6f/A_Choice_To_Be_Proud_Of.png/revision/latest/scale-to-width-down/800?cb=20211011081541",
            "https://static.wikia.nocookie.net/projectsekai/images/1/13/Unchanging_Summer_Festival_T.png/revision/latest/scale-to-width-down/800?cb=20210720191632",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Bask_In_Happiness_T.png/revision/latest/scale-to-width-down/800?cb=20210531075546",
            "https://static.wikia.nocookie.net/projectsekai/images/5/50/A_Night_Of_Defeat_T.png/revision/latest/scale-to-width-down/800?cb=20210430133902",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e7/Waiting_For_You_T.png/revision/latest/scale-to-width-down/800?cb=20210130125810",
            "https://static.wikia.nocookie.net/projectsekai/images/5/50/Because_We%27re_Partners_T.png/revision/latest/scale-to-width-down/800?cb=20201130052935",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c7/Bristling_Irritation_T.png/revision/latest/scale-to-width-down/800?cb=20220522160331",
            "https://static.wikia.nocookie.net/projectsekai/images/0/01/Vivid_BAD_SQUAD_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20220522152905",
            "https://static.wikia.nocookie.net/projectsekai/images/1/19/Well-Known_Big_Shot.png/revision/latest/scale-to-width-down/800?cb=20230807074949",
        ];
        const AKITO_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!! 2022",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐⭐ Provocation Should Be Met With Provocation",
            "⭐⭐⭐⭐ Scattered Ripples",
            "⭐⭐⭐⭐ Words That Hit My Back",
            "⭐⭐⭐⭐ Did You Even Hear Me?",
            "⭐⭐⭐⭐ To Go Beyond This Wall",
            "⭐⭐⭐⭐ Troublesome Adventure",
            "⭐⭐⭐ If You Can't Give Up, Let's Do It Together",
            "⭐⭐⭐⭐ Wielding My Arsenal",
            "⭐⭐⭐⭐ Unfaltering Footsteps",
            "⭐⭐ Return To Regular Life",
            "⭐⭐⭐ The World In My Eyes",
            "⭐⭐⭐⭐ Words I Never Thought I'd Hear",
            "⭐⭐⭐⭐ Two Hearts' Resonant Roar",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐ The View From Up Above",
            "⭐⭐⭐⭐ Unexpected Farewell Gift",
            "⭐⭐⭐ White-Hot Snowball Fight!",
            "⭐⭐⭐⭐ Burnout",
            "⭐⭐⭐⭐ Post-Competition Feast",
            "⭐⭐⭐⭐ Huddle Of Resolve",
            "⭐⭐ I Won't Miss It Next Time",
            "⭐⭐⭐⭐ Tag Terror",
            "⭐⭐⭐⭐ Unyielding Resolve",
            "⭐⭐ Featuring BAD BADTZ-MARU",
            "⭐⭐⭐⭐ Committed Actor",
            "⭐⭐⭐⭐ Flame Passed On",
            "⭐⭐ Brand New Style",
            "⭐⭐ Late-Night Learner",
            "⭐⭐⭐⭐ Outfit Assembler!",
            "⭐⭐⭐⭐ Thirsting Wanderer",
            "⭐⭐⭐ No Way Out In Sight",
            "⭐⭐⭐⭐ Strategy Meeting With Cheesecake",
            "⭐⭐ It's About The Journey",
            "⭐⭐⭐⭐ The Reason For His Words",
            "⭐⭐⭐⭐ Those Wild Cheers",
            "⭐⭐ How We Each Spend Our Days Off",
            "⭐⭐⭐ With The Plushies",
            "⭐⭐⭐⭐ One-Act Morning Practice",
            "⭐⭐⭐⭐ Newfound Enthusiasm",
            "⭐⭐⭐ There’s No Time To Lose!",
            "⭐⭐⭐⭐ No Compromises When Making Chocolates",
            "⭐⭐ Towards Legend",
            "⭐⭐⭐⭐ A Winter Evening Chat",
            "⭐⭐ A Choice To Be Proud Of",
            "⭐⭐⭐⭐ Unchanging Summer Festival",
            "⭐⭐⭐ Bask In Happiness",
            "⭐⭐⭐⭐ A Night Of Defeat",
            "⭐⭐⭐⭐ Waiting For You",
            "⭐⭐⭐⭐ Because We're Partners",
            "⭐⭐⭐ Bristling Irritation",
            "⭐⭐ Vivid BAD SQUAD",
            "⭐ Well-Known Big Shot",
        ];
        const TOYA_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/d/d6/Happy_Birthday%21%21_2026_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20260520154639",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Happy_Birthday%21%21_2025_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20250524150009",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6c/Happy_Birthday%21%21_2024_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20240524150309",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Happy_Birthday%21%21_2023_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20230524234326",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e2/Happy_Birthday%21%21_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20220524154301",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e9/Holding_the_Silhouette_of_%22Heat%22_In_One%27s_Hands_T.png/revision/latest/scale-to-width-down/800?cb=20261130030200",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bf/Sharing_Joy_For_The_First_Time_T.png/revision/latest/scale-to-width-down/800?cb=20260906031308",
            "https://static.wikia.nocookie.net/projectsekai/images/7/73/Received_Wishes_T.png/revision/latest/scale-to-width-down/800?cb=20260719031312",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5d/Coming_Back_Home_Together_T.png/revision/latest/scale-to-width-down/800?cb=20260630031542",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Having_A_Polite_Glass_T.png/revision/latest/scale-to-width-down/800?cb=20260508035043",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9d/The_Will_To_Follow_Through.png/revision/latest/scale-to-width-down/800?cb=20260409060259",
            "https://static.wikia.nocookie.net/projectsekai/images/7/74/The_Sublime_Scent_of_Tea_Wafts_Around.png/revision/latest/scale-to-width-down/800?cb=20260131060127",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e7/Burning_Determination_T.png/revision/latest/scale-to-width-down/800?cb=20260121044026",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d9/A_Read-Aloud%27s_Tough_Journey_T.png/revision/latest/scale-to-width-down/800?cb=20251231030119",
            "https://static.wikia.nocookie.net/projectsekai/images/2/20/His_Faith_In_Me.png/revision/latest/scale-to-width-down/800?cb=20251120060025",
            "https://static.wikia.nocookie.net/projectsekai/images/9/97/The_Best_Souvenirs%21_T.png/revision/latest/scale-to-width-down/800?cb=20250731030059",
            "https://static.wikia.nocookie.net/projectsekai/images/b/ba/Delicious_Cultural_Exposure_T.png/revision/latest/scale-to-width-down/800?cb=20250531030123",
            "https://static.wikia.nocookie.net/projectsekai/images/5/57/Tracing_Brilliant_Memories_T.png/revision/latest/scale-to-width-down/800?cb=20250408030455",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a5/Wielding_Our_Weapons_T.png/revision/latest/scale-to-width-down/800?cb=20250215060037",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0f/Let%27s_Enjoy_The_Movie%21_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20250117204908",
            "https://static.wikia.nocookie.net/projectsekai/images/6/69/On_Foreign_Streets_T.png/revision/latest/scale-to-width-down/800?cb=20250111035438",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9e/Taking_On_A_New_Challenge_T.png/revision/latest/scale-to-width-down/800?cb=20241231060258",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3c/It%27s_Invisible%2C_But_There.png/revision/latest/scale-to-width-down/800?cb=20241021091932",
            "https://static.wikia.nocookie.net/projectsekai/images/3/38/After-School_Assistance_T.png/revision/latest/scale-to-width-down/800?cb=20240930030801",
            "https://static.wikia.nocookie.net/projectsekai/images/1/17/Shared_Admiration_T.png/revision/latest/scale-to-width-down/800?cb=20240809030751",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6d/Don%27t_Let_It_End_Yet.png/revision/latest/scale-to-width-down/800?cb=20240630085903",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4c/Fear_That_I%27ve_Felt_T.png/revision/latest/scale-to-width-down/800?cb=20240430074255",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a7/My_Shackles_Are_The_Key_T.png/revision/latest/scale-to-width-down/800?cb=20240322052816",
            "https://static.wikia.nocookie.net/projectsekai/images/6/69/Trying_My_Hand_At_Modeling%21_T.png/revision/latest/scale-to-width-down/800?cb=20240131110708",
            "https://static.wikia.nocookie.net/projectsekai/images/4/43/Vivid_Color_T.png/revision/latest/scale-to-width-down/800?cb=20240109064632",
            "https://static.wikia.nocookie.net/projectsekai/images/4/42/Featuring_Pochacco_T.png/revision/latest/scale-to-width-down/800?cb=20231205054511",
            "https://static.wikia.nocookie.net/projectsekai/images/2/24/To_The_Costuming_Team%21.png/revision/latest/scale-to-width-down/800?cb=20231130084903",
            "https://static.wikia.nocookie.net/projectsekai/images/d/db/A_Brief_Nap_T.png/revision/latest/scale-to-width-down/800?cb=20231012091355",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1d/Brand_New_Style_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20230930030730",
            "https://static.wikia.nocookie.net/projectsekai/images/7/73/It%27s_Been_A_While_T.png/revision/latest/scale-to-width-down/800?cb=20230810030101",
            "https://static.wikia.nocookie.net/projectsekai/images/5/54/Understanding_The_Gap_T.png/revision/latest/scale-to-width-down/800?cb=20230610030039",
            "https://static.wikia.nocookie.net/projectsekai/images/d/dc/Amid_Unchanging_Warmth_T.png/revision/latest/scale-to-width-down/800?cb=20230228030901",
            "https://static.wikia.nocookie.net/projectsekai/images/3/37/Perfect_Librarian_T.png/revision/latest/scale-to-width-down/800?cb=20230219065358",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Christmas_At_The_Aoyagis%27_T.png/revision/latest/scale-to-width-down/800?cb=20221211030036",
            "https://static.wikia.nocookie.net/projectsekai/images/8/87/From_Now_On%2C_Always_T.png/revision/latest/scale-to-width-down/800?cb=20220920031839",
            "https://static.wikia.nocookie.net/projectsekai/images/5/57/Popping_Puyos_At_Lightspeed_T.png/revision/latest/scale-to-width-down/800?cb=20220731030823",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f5/What_Happened_To_What_I_Felt.png/revision/latest/scale-to-width-down/800?cb=20220711051849",
            "https://static.wikia.nocookie.net/projectsekai/images/1/11/Your_Stomach_Doesn%27t_Lie_T.png/revision/latest/scale-to-width-down/800?cb=20220520071725",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f1/Feelings_That_Were_Buried_T.png/revision/latest/scale-to-width-down/800?cb=20220330144915",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Turning_Excitement_Into_Words_T.png/revision/latest/scale-to-width-down/800?cb=20220329203920",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5d/Outdoor_Cooking%21_T.png/revision/latest/scale-to-width-down/800?cb=20211220152104",
            "https://static.wikia.nocookie.net/projectsekai/images/6/61/Faith_In_Believing_T.png/revision/latest/scale-to-width-down/800?cb=20211011152847",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0e/Respect_For_My_Teammates_T.png/revision/latest/scale-to-width-down/800?cb=20210709091955",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bc/A_Love_Song_Dedicated_To_You_T.png/revision/latest/scale-to-width-down/800?cb=20210531075135",
            "https://static.wikia.nocookie.net/projectsekai/images/d/de/As_Your_Partner.png/revision/latest/scale-to-width-down/800?cb=20210430122023",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fc/A_Bond_Between_Siblings_T.png/revision/latest/scale-to-width-down/800?cb=20210310055136",
            "https://static.wikia.nocookie.net/projectsekai/images/6/68/Maybe_Someday_T.png/revision/latest/scale-to-width-down/800?cb=20210130125942",
            "https://static.wikia.nocookie.net/projectsekai/images/7/76/Unexpected_Talent%3F.png/revision/latest/scale-to-width-down/800?cb=20201211130953",
            "https://static.wikia.nocookie.net/projectsekai/images/6/67/Relaxing_Cafe_Break_T.png/revision/latest/scale-to-width-down/800?cb=20201130051049",
            "https://static.wikia.nocookie.net/projectsekai/images/8/87/Broken_Bonds_T.png/revision/latest/scale-to-width-down/800?cb=20220522160710",
            "https://static.wikia.nocookie.net/projectsekai/images/a/aa/Vivid_BAD_SQUAD_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20220522152928",
            "https://static.wikia.nocookie.net/projectsekai/images/4/40/Classical_Prodigy.png/revision/latest/scale-to-width-down/800?cb=20230807083146",
        ];
        const TOYA_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐⭐ Holding the Silhouette of \"Heat\" In One's Hands",
            "⭐⭐⭐⭐ Sharing Joy For The First Time",
            "⭐⭐⭐⭐ Received Wishes",
            "⭐⭐⭐⭐ Coming Back Home Together",
            "⭐⭐⭐⭐ Having A Polite Glass",
            "⭐⭐ The Will To Follow Through",
            "⭐⭐ The Sublime Scent of Tea Wafts Around",
            "⭐⭐⭐⭐ Burning Determination",
            "⭐⭐⭐⭐ A Read-Aloud's Tough Journey",
            "⭐⭐ His Faith In Me",
            "⭐⭐⭐⭐ The Best Souvenirs!",
            "⭐⭐⭐⭐ Delicious Cultural Exposure",
            "⭐⭐⭐⭐ Tracing Brilliant Memories",
            "⭐⭐⭐⭐ Wielding Our Weapons",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ On Foreign Streets",
            "⭐⭐⭐ Taking On A New Challenge",
            "⭐⭐ It's Invisible, But There",
            "⭐⭐⭐⭐ After-School Assistance",
            "⭐⭐⭐⭐ Shared Admiration",
            "⭐⭐ Don't Let It End Yet",
            "⭐⭐⭐⭐ Fear That I've Felt",
            "⭐⭐⭐⭐ My Shackles Are The Key",
            "⭐⭐⭐ Trying My Hand At Modeling!",
            "⭐⭐⭐⭐ Vivid Color",
            "⭐⭐⭐⭐ Featuring Pochacco",
            "⭐⭐ To The Costuming Team!",
            "⭐⭐⭐ A Brief Nap",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐⭐ It's Been A While",
            "⭐⭐⭐⭐ Understanding The Gap",
            "⭐⭐⭐⭐ Amid Unchanging Warmth",
            "⭐⭐⭐ Perfect Librarian",
            "⭐⭐⭐⭐ Christmas At The Aoyagis'",
            "⭐⭐⭐⭐ From Now On, Always",
            "⭐⭐⭐⭐ Popping Puyos At Lightspeed",
            "⭐⭐ What Happened To What I Felt",
            "⭐⭐⭐ Your Stomach Doesn't Lie",
            "⭐⭐⭐⭐ Feelings That Were Buried",
            "⭐⭐⭐⭐ Turning Excitement Into Words",
            "⭐⭐⭐⭐ Outdoor Cooking!",
            "⭐⭐⭐⭐ Faith In Believing",
            "⭐⭐⭐ Respect For My Teammates",
            "⭐⭐⭐⭐ A Love Song Dedicated To You",
            "⭐⭐ As Your Partner",
            "⭐⭐⭐⭐ A Bond Between Siblings",
            "⭐⭐⭐⭐ Maybe Someday",
            "⭐⭐ Unexpected Talent?",
            "⭐⭐⭐ Relaxing Cafe Break",
            "⭐⭐⭐ Broken Bonds",
            "⭐⭐ Vivid BAD SQUAD",
            "⭐ Classical Prodigy",
        ];
        const TSUKASA_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/1/11/Happy_Birthday%21%21_2026_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20260512153533",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5e/Happy_Birthday%21%21_2025_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20250516150034",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Happy_Birthday%21%21_2024_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20240516151648",
            "https://static.wikia.nocookie.net/projectsekai/images/7/77/Happy_Birthday%21%21_2023_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20230516230730",
            "https://static.wikia.nocookie.net/projectsekai/images/1/10/Happy_Birthday%21%21_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20220516183611",
            "https://static.wikia.nocookie.net/projectsekai/images/0/03/Lively_Voice_Training%21_T.png/revision/latest/scale-to-width-down/800?cb=20261211031314",
            "https://static.wikia.nocookie.net/projectsekai/images/6/60/Buriki_no_Dance_%28Card%29.png/revision/latest/scale-to-width-down/800?cb=20260903060659",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Chaos_Burning_The_Body_T.png/revision/latest/scale-to-width-down/800?cb=20260620025259",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d9/A_Straightforward_Speech_T.png/revision/latest/scale-to-width-down/800?cb=20260517031102",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/A_Youngster%E2%80%99s_Passionate_Words_of_Encouragement_T.png/revision/latest/scale-to-width-down/800?cb=20260330093553",
            "https://static.wikia.nocookie.net/projectsekai/images/9/97/On_A_Sleepless_Night.png/revision/latest/scale-to-width-down/800?cb=20260219100418",
            "https://static.wikia.nocookie.net/projectsekai/images/6/63/A_Blow_Of_Love%27s_Strike%21_T.png/revision/latest/scale-to-width-down/800?cb=20260131045347",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Karma_Showdown_T.png/revision/latest/scale-to-width-down/800?cb=20251231060023",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6a/To_Help_A_Friend_T.png/revision/latest/scale-to-width-down/800?cb=20251110060043",
            "https://static.wikia.nocookie.net/projectsekai/images/1/11/Sinking_Into_Despair_T.png/revision/latest/scale-to-width-down/800?cb=20250830030227",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7b/Taking_The_Stage_T.png/revision/latest/scale-to-width-down/800?cb=20250707030200",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Unwavering_Resolve_T.png/revision/latest/scale-to-width-down/800?cb=20250509030334",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ad/Arresting_Poise.png/revision/latest/scale-to-width-down/800?cb=20250422060111",
            "https://static.wikia.nocookie.net/projectsekai/images/0/00/From_One_Hero_To_Another_T.png/revision/latest/scale-to-width-down/800?cb=20250310030033",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b1/Shining_Stars_Onstage_T.png/revision/latest/scale-to-width-down/800?cb=20250215060039",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b5/Let%27s_Enjoy_The_Movie%21_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20250117204908",
            "https://static.wikia.nocookie.net/projectsekai/images/0/03/Lessons_With_Kikyogumi_T.png/revision/latest/scale-to-width-down/800?cb=20241120061502",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fd/Souvenir_Excitement.png/revision/latest/scale-to-width-down/800?cb=20241110061521",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Training_With_A_Buddy%21_T.png/revision/latest/scale-to-width-down/800?cb=20240910030402",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3f/A_Moment_All_Its_Own_T.png/revision/latest/scale-to-width-down/800?cb=20240709030251",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fe/Sprinting_For_Stardom%21_T.png/revision/latest/scale-to-width-down/800?cb=20240523052932",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a5/Our_Way_Home_T.png/revision/latest/scale-to-width-down/800?cb=20240330035845",
            "https://static.wikia.nocookie.net/projectsekai/images/5/57/Reaching_For_Great_Heights_T.png/revision/latest/scale-to-width-down/800?cb=20240308052115",
            "https://static.wikia.nocookie.net/projectsekai/images/7/72/Meat_Gives_You_Energy%21_T.png/revision/latest/scale-to-width-down/800?cb=20240123062018",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Featuring_Kerokerokeroppi.png/revision/latest/scale-to-width-down/800?cb=20231205042954",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cf/A_Small_Friend_With_A_Big_Part_T.png/revision/latest/scale-to-width-down/800?cb=20231122092529",
            "https://static.wikia.nocookie.net/projectsekai/images/7/78/We%27re_Classmates%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20230930061947",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0f/Brand_New_Style_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20230930030730",
            "https://static.wikia.nocookie.net/projectsekai/images/9/97/Leave_It_To_Me%21_T.png/revision/latest/scale-to-width-down/800?cb=20230920062522",
            "https://static.wikia.nocookie.net/projectsekai/images/8/89/Words_Of_Thanks.png/revision/latest/scale-to-width-down/800?cb=20230821081029",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3c/Let%27s_Settle_This_Now%21_T.png/revision/latest/scale-to-width-down/800?cb=20230630030044",
            "https://static.wikia.nocookie.net/projectsekai/images/4/48/One_Foot_In_Front_Of_The_Other.png/revision/latest/scale-to-width-down/800?cb=20230520193018",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d9/In_Tearful_Eyes%2C_An_Immortal_Bird_T.png/revision/latest/scale-to-width-down/800?cb=20230311030042",
            "https://static.wikia.nocookie.net/projectsekai/images/3/34/Never_Give_Up_T.png/revision/latest/scale-to-width-down/800?cb=20230110063055",
            "https://static.wikia.nocookie.net/projectsekai/images/7/76/Man_Of_Festivity_T.png/revision/latest/scale-to-width-down/800?cb=20221231030102",
            "https://static.wikia.nocookie.net/projectsekai/images/8/83/A_Rush_Of_Excitement_T.png/revision/latest/scale-to-width-down/800?cb=20221021030112",
            "https://static.wikia.nocookie.net/projectsekai/images/4/44/A_Persistent_Game_Of_Tag_T.png/revision/latest/scale-to-width-down/800?cb=20220620030747",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ac/Star_Melody_T.png/revision/latest/scale-to-width-down/800?cb=20220411031134",
            "https://static.wikia.nocookie.net/projectsekai/images/a/aa/An_Emergency_Meeting%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20240117095827",
            "https://static.wikia.nocookie.net/projectsekai/images/3/35/Dance%21_And%21_Sing%21_T.png/revision/latest/scale-to-width-down/800?cb=20220112092252",
            "https://static.wikia.nocookie.net/projectsekai/images/8/87/An_Officer%27s_Crisis_T.png/revision/latest/scale-to-width-down/800?cb=20211021062957",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cf/Backstage_Encouragement_T.png/revision/latest/scale-to-width-down/800?cb=20211001233913",
            "https://static.wikia.nocookie.net/projectsekai/images/d/da/The_Outcome_Of_My_Choice_T.png/revision/latest/scale-to-width-down/800?cb=20220522170249",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4f/Big_Brother%27s_Agony_T.png/revision/latest/scale-to-width-down/800?cb=20210310053530",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b5/Balloon_Presenter.png/revision/latest/scale-to-width-down/800?cb=20210228084912",
            "https://static.wikia.nocookie.net/projectsekai/images/0/03/I%27ll_Introduce_You%21_T.png/revision/latest/scale-to-width-down/800?cb=20210209063736",
            "https://static.wikia.nocookie.net/projectsekai/images/6/63/New_Year%27s_With_All.png/revision/latest/scale-to-width-down/800?cb=20201230090851",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4b/I%27m_The_Lead%21_T.png/revision/latest/scale-to-width-down/800?cb=20201210063832",
            "https://static.wikia.nocookie.net/projectsekai/images/4/43/Zombies%3F%21_Time_To_Panic%21_T.png/revision/latest/scale-to-width-down/800?cb=20201104121445",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b0/Mascot_Greeting_T.png/revision/latest/scale-to-width-down/800?cb=20220522161248",
            "https://static.wikia.nocookie.net/projectsekai/images/3/32/Wonderlands_x_Showtime_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20220522153138",
            "https://static.wikia.nocookie.net/projectsekai/images/0/03/Headed_For_Stardom%21.png/revision/latest/scale-to-width-down/800?cb=20230807100033",
        ];
        const TSUKASA_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐⭐ Lively Voice Training!",
            "⭐⭐⭐⭐ Buriki no Dance",
            "⭐⭐⭐⭐ Chaos Burning The Body",
            "⭐⭐⭐⭐ A Straightforward Speech",
            "⭐⭐⭐ A Youngster’s Passionate Words of Encouragement",
            "⭐⭐ On A Sleepless Night",
            "⭐⭐⭐⭐ A Blow Of Love's Strike!",
            "⭐⭐⭐ Karma Showdown",
            "⭐⭐⭐ To Help A Friend",
            "⭐⭐⭐⭐ Sinking Into Despair",
            "⭐⭐⭐⭐ Taking The Stage",
            "⭐⭐⭐⭐ Unwavering Resolve",
            "⭐⭐ Arresting Poise",
            "⭐⭐⭐⭐ From One Hero To Another",
            "⭐⭐⭐⭐ Shining Stars Onstage",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐ Lessons With Kikyogumi",
            "⭐⭐ Souvenir Excitement",
            "⭐⭐⭐⭐ Training With A Buddy!",
            "⭐⭐⭐⭐ A Moment All Its Own",
            "⭐⭐⭐⭐ Sprinting For Stardom!",
            "⭐⭐⭐⭐ Our Way Home",
            "⭐⭐⭐⭐ Reaching For Great Heights",
            "⭐⭐⭐ Meat Gives You Energy!",
            "⭐⭐ Featuring Kerokerokeroppi",
            "⭐⭐⭐⭐ A Small Friend With A Big Part",
            "⭐⭐⭐⭐ We're Classmates?!",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐ Leave It To Me!",
            "⭐⭐ Words Of Thanks",
            "⭐⭐⭐⭐ Let's Settle This Now!",
            "⭐⭐ One Foot In Front Of The Other",
            "⭐⭐⭐⭐ In Tearful Eyes, An Immortal Bird",
            "⭐⭐⭐ Never Give Up",
            "⭐⭐⭐⭐ Man Of Festivity",
            "⭐⭐⭐⭐ A Rush Of Excitement",
            "⭐⭐⭐⭐ A Persistent Game Of Tag",
            "⭐⭐⭐⭐ Star Melody",
            "⭐⭐⭐⭐ An Emergency Meeting?!",
            "⭐⭐⭐⭐ Dance! And! Sing!",
            "⭐⭐⭐ An Officer's Crisis",
            "⭐⭐⭐⭐ Backstage Encouragement",
            "⭐⭐⭐⭐ The Outcome Of My Choice",
            "⭐⭐⭐⭐ Big Brother's Agony",
            "⭐⭐ Balloon Presenter",
            "⭐⭐⭐ I'll Introduce You!",
            "⭐⭐ New Year's With All",
            "⭐⭐⭐⭐ I'm The Lead!",
            "⭐⭐⭐⭐ Zombies?! Time To Panic!",
            "⭐⭐⭐ Mascot Greeting",
            "⭐⭐ Wonderlands x Showtime",
            "⭐ Headed For Stardom!",
        ];
        const EMU_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/3/3d/Happy_Birthday%21%21_2026_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20260904150300",
            "https://static.wikia.nocookie.net/projectsekai/images/3/32/Happy_Birthday%21%21_2025_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20250908165852",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2e/Happy_Birthday%21%21_2024_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20240908150154",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e2/Happy_Birthday%21%21_2023_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20230908193329",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Happy_Birthday%21%21_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20220908160410",
            "https://static.wikia.nocookie.net/projectsekai/images/6/62/Looking_For_Miracle_Crystals.png/revision/latest/scale-to-width-down/800?cb=20261211060204",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/Full_Power_English%21_T.png/revision/latest/scale-to-width-down/800?cb=20260914034018",
            "https://static.wikia.nocookie.net/projectsekai/images/d/de/Always_Deep_In_My_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20260620025426",
            "https://static.wikia.nocookie.net/projectsekai/images/2/29/Face_Forward_And_Keep_Walking_T.png/revision/latest/scale-to-width-down/800?cb=20260418031341",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fa/The_Enthusiastic_Cheerleading_Captain.png/revision/latest/scale-to-width-down/800?cb=20260330093619",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fd/Smiley_Stamp_Rally_T.png/revision/latest/scale-to-width-down/800?cb=20250930060014",
            "https://static.wikia.nocookie.net/projectsekai/images/9/95/Surprise_Lookalike%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20260219041118",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a6/My_Place_To_Come_Back_To_T.png/revision/latest/scale-to-width-down/800?cb=20251231030115",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d7/Fun_Sweet_Friend%21_T.png/revision/latest/scale-to-width-down/800?cb=20251210060016",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a2/Happy_Happy_Hostess_T.png/revision/latest/scale-to-width-down/800?cb=20251110030035",
            "https://static.wikia.nocookie.net/projectsekai/images/9/90/Smiling_Fairy_T.png/revision/latest/scale-to-width-down/800?cb=20250830030228",
            "https://static.wikia.nocookie.net/projectsekai/images/8/83/Eyes_On_Other_Troupes.png/revision/latest/scale-to-width-down/800?cb=20250707060002",
            "https://static.wikia.nocookie.net/projectsekai/images/4/47/At_A_Stage_Full_Of_Smiles_T.png/revision/latest/scale-to-width-down/800?cb=20250509030334",
            "https://static.wikia.nocookie.net/projectsekai/images/d/de/Clear-Eyed_To_The_Future_T.png/revision/latest/scale-to-width-down/800?cb=20250422030204",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bd/Helping_You_Show_Thanks_T.png/revision/latest/scale-to-width-down/800?cb=20250228030041",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f6/Let%27s_Enjoy_The_Movie%21_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20250117204911",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c3/Building_Our_Candy_Town%E2%99%AA.png/revision/latest/scale-to-width-down/800?cb=20241221111456",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Dream_Study_Session%3F_T.png/revision/latest/scale-to-width-down/800?cb=20241120030648",
            "https://static.wikia.nocookie.net/projectsekai/images/5/51/I%27m_The_Meow-Meow_Monster%21_T.png/revision/latest/scale-to-width-down/800?cb=20240831030118",
            "https://static.wikia.nocookie.net/projectsekai/images/5/50/Beware_Of_Thieves%21_T.png/revision/latest/scale-to-width-down/800?cb=20240709062636",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Smirk_Of_A_Winner_T.png/revision/latest/scale-to-width-down/800?cb=20240523052725",
            "https://static.wikia.nocookie.net/projectsekai/images/4/45/A_Momentary_Reunion_T.png/revision/latest/scale-to-width-down/800?cb=20240330041457",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7e/Let%27s_Think_Together_T.png/revision/latest/scale-to-width-down/800?cb=20240308052158",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b3/Group_Film_Viewing%E2%98%86.png/revision/latest/scale-to-width-down/800?cb=20240123062040",
            "https://static.wikia.nocookie.net/projectsekai/images/7/72/Featuring_Cinnamoroll_T.png/revision/latest/scale-to-width-down/800?cb=20231205054525",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7d/1920s_Girl%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20231122092231",
            "https://static.wikia.nocookie.net/projectsekai/images/d/da/Brand_New_Style_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20230930030730",
            "https://static.wikia.nocookie.net/projectsekai/images/3/33/A_Sweet%2C_Sweet_Memory_T.png/revision/latest/scale-to-width-down/800?cb=20230911080135",
            "https://static.wikia.nocookie.net/projectsekai/images/b/ba/A_World_Of_Smiles_T.png/revision/latest/scale-to-width-down/800?cb=20230821030051",
            "https://static.wikia.nocookie.net/projectsekai/images/5/51/A_Day_Out_With_Sis%E2%98%86.png/revision/latest/scale-to-width-down/800?cb=20230731063154",
            "https://static.wikia.nocookie.net/projectsekai/images/8/84/Enter_Count_Otori%21_T.png/revision/latest/scale-to-width-down/800?cb=20230531030017",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9f/After_A_Dream_T.png/revision/latest/scale-to-width-down/800?cb=20230520134042",
            "https://static.wikia.nocookie.net/projectsekai/images/1/12/Quack_%E2%98%86_A_Ducky_Endeavor%21_T.png/revision/latest/scale-to-width-down/800?cb=20230311030027",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ef/The_Sparkle_In_Your_Eyes_T.png/revision/latest/scale-to-width-down/800?cb=20230110030227",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c3/Let%27s_Do_Some_Improv%E2%99%AA.png/revision/latest/scale-to-width-down/800?cb=20221021070622",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c4/The_Same_Face_As_Mr._Octopus%E2%98%86_T.png/revision/latest/scale-to-width-down/800?cb=20220909031918",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ae/Our_Eyes_Are_Sparkling%E2%98%86_T.png/revision/latest/scale-to-width-down/800?cb=20220731030742",
            "https://static.wikia.nocookie.net/projectsekai/images/8/83/Fishing_Before_The_Storm_T.png/revision/latest/scale-to-width-down/800?cb=20220620030734",
            "https://static.wikia.nocookie.net/projectsekai/images/3/31/Operation_Smile_Was_A_Great_Success%21_T.png/revision/latest/scale-to-width-down/800?cb=20220411142203",
            "https://static.wikia.nocookie.net/projectsekai/images/3/30/Surprise%E2%98%86For%E2%98%86My%E2%98%86Family_T.png/revision/latest/scale-to-width-down/800?cb=20220131151939",
            "https://static.wikia.nocookie.net/projectsekai/images/e/eb/Private_Emu%27s_Investigating%21_T.png/revision/latest/scale-to-width-down/800?cb=20230113004154",
            "https://static.wikia.nocookie.net/projectsekai/images/9/93/Ju-Ju-Ju-Juuump%21_T.png/revision/latest/scale-to-width-down/800?cb=20211021074539",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/The_Smiles_I_Want_to_Protect.png/revision/latest/scale-to-width-down/800?cb=20210820071154",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c8/The_Barbeque_Magistrate%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20210731071102",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0f/Our_Feelings_Become_One_T.png/revision/latest/scale-to-width-down/800?cb=20220522170448",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1b/An_Irreplaceable_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20210228084706",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5d/Reindeer_Headband%E2%98%86.png/revision/latest/scale-to-width-down/800?cb=20201220074146",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f1/Sprint%21_Relay_Anchor%E2%98%86_T.png/revision/latest/scale-to-width-down/800?cb=20201109065051",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e7/Panda_Rider_T.png/revision/latest/scale-to-width-down/800?cb=20201104121539",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8b/Time_For_A_Strategy_Meeting%21_T.png/revision/latest/scale-to-width-down/800?cb=20220522161434",
            "https://static.wikia.nocookie.net/projectsekai/images/8/88/Wonderlands_x_Showtime_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20220522153215",
            "https://static.wikia.nocookie.net/projectsekai/images/1/16/Hyper%E2%98%85Positive.png/revision/latest/scale-to-width-down/800?cb=20230807080815",
        ];
        const EMU_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐ Looking For Miracle Crystals",
            "⭐⭐⭐⭐ Full Power English!",
            "⭐⭐⭐⭐ Always Deep In My Heart",
            "⭐⭐⭐⭐ Face Forward And Keep Walking",
            "⭐⭐ The Enthusiastic Cheerleading Captain",
            "⭐⭐⭐ Smiley Stamp Rally",
            "⭐⭐⭐⭐ Surprise Lookalike?!",
            "⭐⭐⭐⭐ My Place To Come Back To",
            "⭐⭐⭐ Fun Sweet Friend!",
            "⭐⭐⭐⭐ Happy Happy Hostess",
            "⭐⭐⭐⭐ Smiling Fairy",
            "⭐⭐ Eyes On Other Troupes",
            "⭐⭐⭐⭐ At A Stage Full Of Smiles",
            "⭐⭐⭐⭐ Clear-Eyed To The Future",
            "⭐⭐⭐⭐ Helping You Show Thanks",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐ Building Our Candy Town♪",
            "⭐⭐⭐⭐ Dream Study Session?",
            "⭐⭐⭐⭐ I'm The Meow-Meow Monster!",
            "⭐⭐⭐ Beware Of Thieves!",
            "⭐⭐⭐⭐ Smirk Of A Winner",
            "⭐⭐⭐⭐ A Momentary Reunion",
            "⭐⭐⭐⭐ Let's Think Together",
            "⭐⭐ Group Film Viewing☆",
            "⭐⭐⭐⭐ Featuring Cinnamoroll",
            "⭐⭐⭐ 1920s Girl♪",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐ A Sweet, Sweet Memory",
            "⭐⭐⭐⭐ A World Of Smiles",
            "⭐⭐ A Day Out With Sis☆",
            "⭐⭐⭐⭐ Enter Count Otori!",
            "⭐⭐⭐ After A Dream",
            "⭐⭐⭐⭐ Quack ☆ A Ducky Endeavor!",
            "⭐⭐⭐⭐ The Sparkle In Your Eyes",
            "⭐⭐ Let's Do Some Improv♪",
            "⭐⭐⭐⭐ The Same Face As Mr. Octopus☆",
            "⭐⭐⭐⭐ Our Eyes Are Sparkling☆",
            "⭐⭐⭐⭐ Fishing Before The Storm",
            "⭐⭐⭐ Operation Smile Was A Great Success!",
            "⭐⭐⭐⭐ Surprise☆For☆My☆Family",
            "⭐⭐⭐⭐ Private Emu's Investigating!",
            "⭐⭐⭐⭐ Ju-Ju-Ju-Juuump!",
            "⭐⭐ The Smiles I Want to Protect",
            "⭐⭐⭐⭐ The Barbeque Magistrate?!",
            "⭐⭐⭐⭐ Our Feelings Become One",
            "⭐⭐⭐⭐ An Irreplaceable Smile",
            "⭐⭐ Reindeer Headband☆",
            "⭐⭐⭐⭐ Sprint! Relay Anchor☆",
            "⭐⭐⭐ Panda Rider",
            "⭐⭐⭐ Time For A Strategy Meeting!",
            "⭐⭐ Wonderlands x Showtime",
            "⭐ Hyper★Positive",
        ];
        const NENE_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Happy_Birthday%21%21_2026_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20260715150012",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c6/Happy_Birthday%21%21_2025_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20250719150017",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c0/Happy_Birthday%21%21_2024_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20240719154703",
            "https://static.wikia.nocookie.net/projectsekai/images/1/15/Happy_Birthday%21%21_2023_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20230719162038",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9e/Happy_Birthday%21%21_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20220718170752",
            "https://static.wikia.nocookie.net/projectsekai/images/f/ff/A_Small_Sense_Of_Discomfort_T.png/revision/latest/scale-to-width-down/800?cb=20261211060218",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d4/Burning_That_Longing_Into_My_Memory_T.png/revision/latest/scale-to-width-down/800?cb=20260914034151",
            "https://static.wikia.nocookie.net/projectsekai/images/0/09/Guide_Of_The_Forest_T.png/revision/latest/scale-to-width-down/800?cb=20260817032333",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0e/Facing_The_Suffering_T.png/revision/latest/scale-to-width-down/800?cb=20260620070825",
            "https://static.wikia.nocookie.net/projectsekai/images/d/dc/A_%22Me%22_That_Seems_Like_You_T.png/revision/latest/scale-to-width-down/800?cb=20260630031658",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1a/The_Feelings_I_Can%27t_Convey_T.png/revision/latest/scale-to-width-down/800?cb=20260330032539",
            "https://static.wikia.nocookie.net/projectsekai/images/2/28/Battle_In_Front_Of_The_Mirror_T.png/revision/latest/scale-to-width-down/800?cb=20260219095726",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9e/The_Flower_Blooms_T.png/revision/latest/scale-to-width-down/800?cb=20251110030032",
            "https://static.wikia.nocookie.net/projectsekai/images/6/66/Super_Special_Practice_Session%21_T.png/revision/latest/scale-to-width-down/800?cb=20250919040553",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/Little_Princess.png/revision/latest/scale-to-width-down/800?cb=20250830070539",
            "https://static.wikia.nocookie.net/projectsekai/images/0/01/Getting_You_Snacks_T.png/revision/latest/scale-to-width-down/800?cb=20250707030203",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b2/I_Can%27t_Rest_T.png/revision/latest/scale-to-width-down/800?cb=20250509030335",
            "https://static.wikia.nocookie.net/projectsekai/images/9/99/Feeling_In_Each_Step_T.png/revision/latest/scale-to-width-down/800?cb=20250422030208",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f0/Trying_On_Cuteness_T.png/revision/latest/scale-to-width-down/800?cb=20250310060016",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ab/A_Tail_On_Screen_T.png/revision/latest/scale-to-width-down/800?cb=20250220030344",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Let%27s_Enjoy_The_Movie%21_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20250117204910",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3e/Unwavering_Gaze_T.png/revision/latest/scale-to-width-down/800?cb=20241120030819",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a2/A_Dream_On_A_Melody_T.png/revision/latest/scale-to-width-down/800?cb=20240930030537",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8b/Swept_Up_In_The_Edo_Streets.png/revision/latest/scale-to-width-down/800?cb=20240709062827",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2f/Into_A_Magical_Dress_T.png/revision/latest/scale-to-width-down/800?cb=20240531050618",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8a/Understanding_Tokiwa_Gozen.png/revision/latest/scale-to-width-down/800?cb=20240523062719",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fd/Who_We_Want_To_Be_T.png/revision/latest/scale-to-width-down/800?cb=20240308052246",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4f/I%27m_Used_To_Setup_Now_T.png/revision/latest/scale-to-width-down/800?cb=20240123040017",
            "https://static.wikia.nocookie.net/projectsekai/images/4/44/Featuring_U%E3%83%BBSA%E3%83%BBHA%E3%83%BBNA.png/revision/latest/scale-to-width-down/800?cb=20231205043710",
            "https://static.wikia.nocookie.net/projectsekai/images/6/60/Determined_Director_T.png/revision/latest/scale-to-width-down/800?cb=20231130080840",
            "https://static.wikia.nocookie.net/projectsekai/images/1/14/Nervous_Departure.png/revision/latest/scale-to-width-down/800?cb=20231122091817",
            "https://static.wikia.nocookie.net/projectsekai/images/d/db/Brand_New_Style_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20230930030729",
            "https://static.wikia.nocookie.net/projectsekai/images/c/ce/Everything%2C_Even_Sorrow_T.png/revision/latest/scale-to-width-down/800?cb=20230821030032",
            "https://static.wikia.nocookie.net/projectsekai/images/7/70/Because_I%27m_Not_Enough_T.png/revision/latest/scale-to-width-down/800?cb=20230520030110",
            "https://static.wikia.nocookie.net/projectsekai/images/2/22/Gentle_Encouragement_From_Afar.png/revision/latest/scale-to-width-down/800?cb=20230511100041",
            "https://static.wikia.nocookie.net/projectsekai/images/8/89/To_Become_The_Canary_T.png/revision/latest/scale-to-width-down/800?cb=20230330072203",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d6/The_Gap_Is_Laid_Bare_T.png/revision/latest/scale-to-width-down/800?cb=20230311030014",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bf/Hold_Them_In_Your_Mind_T.png/revision/latest/scale-to-width-down/800?cb=20230131030331",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a4/Lessons_Learnt_Alone.png/revision/latest/scale-to-width-down/800?cb=20230110062954",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f9/Drive_GO%21_GO%21_T.png/revision/latest/scale-to-width-down/800?cb=20221231071349",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d3/A_Childhood_Friend%27s_Gaze_T.png/revision/latest/scale-to-width-down/800?cb=20221021030102",
            "https://static.wikia.nocookie.net/projectsekai/images/9/91/I%27m_Not_Losing_My_Target_T.png/revision/latest/scale-to-width-down/800?cb=20220731030642",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7c/Thank_You_For_Playing_With_Us_T.png/revision/latest/scale-to-width-down/800?cb=20220620030800",
            "https://static.wikia.nocookie.net/projectsekai/images/4/46/The_Little_Squirrels%27_Invitation_T.png/revision/latest/scale-to-width-down/800?cb=20220411032949",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d6/I_Thought_It_Was_Game_Over_T.png/revision/latest/scale-to-width-down/800?cb=20230113010336",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7c/Dazzling_Dream_Stage_T.png/revision/latest/scale-to-width-down/800?cb=20211231153559",
            "https://static.wikia.nocookie.net/projectsekai/images/2/28/A_Shy_Visitor_T.png/revision/latest/scale-to-width-down/800?cb=20211021062846",
            "https://static.wikia.nocookie.net/projectsekai/images/5/57/Celebrate_With_Fireworks_T.png/revision/latest/scale-to-width-down/800?cb=20210820071456",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a6/The_Confidence_You_Gave_Me_T.png/revision/latest/scale-to-width-down/800?cb=20220522170843",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Messenger_Of_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20210228084439",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ab/Gift_From_Above_T.png/revision/latest/scale-to-width-down/800?cb=20201218100804",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7e/Animal_Cotton_Candy%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20201210063824",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b9/Wonder_Wand.png/revision/latest/scale-to-width-down/800?cb=20201106094320",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3f/Backstage_Operator_T.png/revision/latest/scale-to-width-down/800?cb=20220522161525",
            "https://static.wikia.nocookie.net/projectsekai/images/1/18/Wonderlands_x_Showtime_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20220522153235",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f8/Sharp-Tongued_And_Unsociable.png/revision/latest/scale-to-width-down/800?cb=20250910205925",
        ];
        const NENE_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐ A Small Sense Of Discomfort",
            "⭐⭐⭐⭐ Burning That Longing Into My Memory",
            "⭐⭐⭐⭐ Guide Of The Forest",
            "⭐⭐⭐ Facing The Suffering",
            "⭐⭐⭐⭐ A \"Me\" That Seems Like You",
            "⭐⭐⭐⭐ The Feelings I Can't Convey",
            "⭐⭐⭐ Battle In Front Of The Mirror",
            "⭐⭐⭐⭐ The Flower Blooms",
            "⭐⭐⭐⭐ Super Special Practice Session!",
            "⭐⭐ Little Princess",
            "⭐⭐⭐⭐ Getting You Snacks",
            "⭐⭐⭐⭐ I Can't Rest",
            "⭐⭐⭐⭐ Feeling In Each Step",
            "⭐⭐⭐ Trying On Cuteness",
            "⭐⭐⭐⭐ A Tail On Screen",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ Unwavering Gaze",
            "⭐⭐⭐⭐ A Dream On A Melody",
            "⭐⭐ Swept Up In The Edo Streets",
            "⭐⭐⭐⭐ Into A Magical Dress",
            "⭐⭐ Understanding Tokiwa Gozen",
            "⭐⭐⭐⭐ Who We Want To Be",
            "⭐⭐⭐⭐ I'm Used To Setup Now",
            "⭐⭐ Featuring U・SA・HA・NA",
            "⭐⭐⭐⭐ Determined Director",
            "⭐⭐ Nervous Departure",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐⭐ Everything, Even Sorrow",
            "⭐⭐⭐⭐ Because I'm Not Enough",
            "⭐⭐ Gentle Encouragement From Afar",
            "⭐⭐⭐ To Become The Canary",
            "⭐⭐⭐⭐ The Gap Is Laid Bare",
            "⭐⭐⭐⭐ Hold Them In Your Mind",
            "⭐⭐ Lessons Learnt Alone",
            "⭐⭐⭐ Drive GO! GO!",
            "⭐⭐⭐⭐ A Childhood Friend's Gaze",
            "⭐⭐⭐⭐ I'm Not Losing My Target",
            "⭐⭐⭐⭐ Thank You For Playing With Us",
            "⭐⭐⭐⭐ The Little Squirrels' Invitation",
            "⭐⭐⭐ I Thought It Was Game Over",
            "⭐⭐⭐⭐ Dazzling Dream Stage",
            "⭐⭐⭐⭐ A Shy Visitor",
            "⭐⭐⭐⭐ Celebrate With Fireworks",
            "⭐⭐⭐⭐ The Confidence You Gave Me",
            "⭐⭐⭐⭐ Messenger Of Feelings",
            "⭐⭐⭐⭐ Gift From Above",
            "⭐⭐⭐ Animal Cotton Candy♪",
            "⭐⭐ Wonder Wand",
            "⭐⭐⭐ Backstage Operator",
            "⭐⭐ Wonderlands x Showtime",
            "⭐ Sharp-Tongued And Unsociable",
        ];
        const RUI_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/d/d9/Happy_Birthday%21%21_2026_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20260619150646",
            "https://static.wikia.nocookie.net/projectsekai/images/e/eb/Happy_Birthday%21%21_2025_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20250623150053",
            "https://static.wikia.nocookie.net/projectsekai/images/1/18/Happy_Birthday%21%21_2024_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20240623150002",
            "https://static.wikia.nocookie.net/projectsekai/images/1/19/Happy_Birthday%21%21_2023_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20230624094936",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Happy_Birthday%21%21_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20220623170620",
            "https://static.wikia.nocookie.net/projectsekai/images/1/15/An_Irresistible_Pull_T.png/revision/latest/scale-to-width-down/800?cb=20261211031344",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0b/A_Device_That_Brings_Smiles_T.png/revision/latest/scale-to-width-down/800?cb=20260930031623",
            "https://static.wikia.nocookie.net/projectsekai/images/8/86/Get_a_Good_One_T.png/revision/latest/scale-to-width-down/800?cb=20260914073016",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f3/A_Clouded_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20260719031235",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e8/The_End_Of_Sorrow_T.png/revision/latest/scale-to-width-down/800?cb=20260620025059",
            "https://static.wikia.nocookie.net/projectsekai/images/4/48/What_I_Imagined_T.png/revision/latest/scale-to-width-down/800?cb=20260330032737",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e7/A_Slapstick_Shooting_In_Space%21_T.png/revision/latest/scale-to-width-down/800?cb=20260219041628",
            "https://static.wikia.nocookie.net/projectsekai/images/7/79/A_Sorcerer%27s_True_Skill_T.png/revision/latest/scale-to-width-down/800?cb=20260131060131",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d8/A_Flood_Of_Ideas.png/revision/latest/scale-to-width-down/800?cb=20251110060042",
            "https://static.wikia.nocookie.net/projectsekai/images/3/35/Featuring_Gozarutchi.png/revision/latest/scale-to-width-down/800?cb=20250919044156",
            "https://static.wikia.nocookie.net/projectsekai/images/3/39/Passionate_Prop_Making_T.png/revision/latest/scale-to-width-down/800?cb=20250830030229",
            "https://static.wikia.nocookie.net/projectsekai/images/3/39/How_Far_I_Have_To_Go_T.png/revision/latest/scale-to-width-down/800?cb=20250707030154",
            "https://static.wikia.nocookie.net/projectsekai/images/2/27/A_Step_Closer_To_My_Dream_T.png/revision/latest/scale-to-width-down/800?cb=20250509030340",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e5/Illegal_Veggie_Dumping_T.png/revision/latest/scale-to-width-down/800?cb=20250422060114",
            "https://static.wikia.nocookie.net/projectsekai/images/d/de/A_Director%27s_Meticulous_Magic.png/revision/latest/scale-to-width-down/800?cb=20250220060029",
            "https://static.wikia.nocookie.net/projectsekai/images/6/69/Magic_and_Science_Combined_T.png/revision/latest/scale-to-width-down/800?cb=20250215060044",
            "https://static.wikia.nocookie.net/projectsekai/images/9/94/Let%27s_Enjoy_The_Movie%21_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20250117204911",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Operation-_Meet_Santa%21_T.png/revision/latest/scale-to-width-down/800?cb=20241221030147",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0d/To_The_Undersea_Show%21.png/revision/latest/scale-to-width-down/800?cb=20241120061536",
            "https://static.wikia.nocookie.net/projectsekai/images/0/02/Admiring_My_Treasures_T.png/revision/latest/scale-to-width-down/800?cb=20240930030836",
            "https://static.wikia.nocookie.net/projectsekai/images/8/80/Stoic_Villain%3F_T.png/revision/latest/scale-to-width-down/800?cb=20240709030405",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1c/Tengu_Swordsmanship_T.png/revision/latest/scale-to-width-down/800?cb=20240523062536",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c6/An_Unexpected_Find%21.png/revision/latest/scale-to-width-down/800?cb=20240330063259",
            "https://static.wikia.nocookie.net/projectsekai/images/0/00/A_Greeting_In_Return_T.png/revision/latest/scale-to-width-down/800?cb=20240308052337",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b3/Words_Overheard_T.png/revision/latest/scale-to-width-down/800?cb=20240123034528",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4a/Featuring_Hangyodon.png/revision/latest/scale-to-width-down/800?cb=20231205043744",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/Piqued_Curiosity_T.png/revision/latest/scale-to-width-down/800?cb=20231122092815",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e2/Brand_New_Style_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20230930030729",
            "https://static.wikia.nocookie.net/projectsekai/images/6/60/Talking_At_Dusk_T.png/revision/latest/scale-to-width-down/800?cb=20230920031526",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ad/Troubled_At_Midnight_T.png/revision/latest/scale-to-width-down/800?cb=20230821081431",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cf/Sentimental_Snapshot_T.png/revision/latest/scale-to-width-down/800?cb=20230630030110",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4e/You_Can_Always_Come_To_Us_T.png/revision/latest/scale-to-width-down/800?cb=20230520030047",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d1/Secret_Weapon_-_Robo-Phoenix%21_T.png/revision/latest/scale-to-width-down/800?cb=20230311070457",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3b/A_Sudden_Trial_T.png/revision/latest/scale-to-width-down/800?cb=20230228032125",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2c/I_Can%27t_Just_Lose%2C_Can_I%3F_T.png/revision/latest/scale-to-width-down/800?cb=20230110030111",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Blowing_In_The_Evening_Breeze_T.png/revision/latest/scale-to-width-down/800?cb=20221021030124",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5f/Words_Of_Encouragement_T.png/revision/latest/scale-to-width-down/800?cb=20220930030107",
            "https://static.wikia.nocookie.net/projectsekai/images/0/00/Survival_Challenge%21.png/revision/latest/scale-to-width-down/800?cb=20220620060613",
            "https://static.wikia.nocookie.net/projectsekai/images/9/96/Brilliance_At_Twilight_T.png/revision/latest/scale-to-width-down/800?cb=20220510030654",
            "https://static.wikia.nocookie.net/projectsekai/images/a/af/Appreciating_That_Spirit_T.png/revision/latest/scale-to-width-down/800?cb=20220411142214",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3c/Rainbow%E2%98%86Cast.png/revision/latest/scale-to-width-down/800?cb=20220112093313",
            "https://static.wikia.nocookie.net/projectsekai/images/1/12/Endless_Imagination_%26_Challenges_T.png/revision/latest/scale-to-width-down/800?cb=20211231153547",
            "https://static.wikia.nocookie.net/projectsekai/images/4/46/Longing_for_the_Old_Days_T.png/revision/latest/scale-to-width-down/800?cb=20211021090913",
            "https://static.wikia.nocookie.net/projectsekai/images/4/48/Backstage_Alchemist_T.png/revision/latest/scale-to-width-down/800?cb=20210820071409",
            "https://static.wikia.nocookie.net/projectsekai/images/e/eb/Fantastic_Planner_T.png/revision/latest/scale-to-width-down/800?cb=20210531075328",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6e/Runaway_Thought_Process_T.png/revision/latest/scale-to-width-down/800?cb=20210510060616",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1c/The_Fire_Within_T.png/revision/latest/scale-to-width-down/800?cb=20210228084327",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b7/Beastly_Madness.png/revision/latest/scale-to-width-down/800?cb=20210209063924",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4e/Sound_Sleep_T.png/revision/latest/scale-to-width-down/800?cb=20201218100656",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Unexpected_Happenings_T.png/revision/latest/scale-to-width-down/800?cb=20201103154414",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fb/Evasive_Entertainer_T.png/revision/latest/scale-to-width-down/800?cb=20220522161609",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7f/Wonderlands_x_Showtime_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20220522153255",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Carefree_Prodigy.png/revision/latest/scale-to-width-down/800?cb=20230807095604",
        ];
        const RUI_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐⭐ An Irresistible Pull",
            "⭐⭐⭐⭐ A Device That Brings Smiles",
            "⭐⭐⭐ Get a Good One",
            "⭐⭐⭐⭐ A Clouded Heart",
            "⭐⭐⭐⭐ The End Of Sorrow",
            "⭐⭐⭐⭐ What I Imagined",
            "⭐⭐⭐⭐ A Slapstick Shooting In Space!",
            "⭐⭐⭐ A Sorcerer's True Skill",
            "⭐⭐ A Flood Of Ideas",
            "⭐⭐ Featuring Gozarutchi",
            "⭐⭐⭐⭐ Passionate Prop Making",
            "⭐⭐⭐⭐ How Far I Have To Go",
            "⭐⭐⭐⭐ A Step Closer To My Dream",
            "⭐⭐⭐ Illegal Veggie Dumping",
            "⭐⭐ A Director's Meticulous Magic",
            "⭐⭐⭐⭐ Magic and Science Combined",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ Operation: Meet Santa!",
            "⭐⭐ To The Undersea Show!",
            "⭐⭐⭐⭐ Admiring My Treasures",
            "⭐⭐⭐⭐ Stoic Villain?",
            "⭐⭐⭐ Tengu Swordsmanship",
            "⭐⭐ An Unexpected Find!",
            "⭐⭐⭐⭐ A Greeting In Return",
            "⭐⭐⭐⭐ Words Overheard",
            "⭐⭐ Featuring Hangyodon",
            "⭐⭐⭐⭐ Piqued Curiosity",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐⭐ Talking At Dusk",
            "⭐⭐⭐ Troubled At Midnight",
            "⭐⭐⭐⭐ Sentimental Snapshot",
            "⭐⭐⭐⭐ You Can Always Come To Us",
            "⭐⭐⭐ Secret Weapon: Robo-Phoenix!",
            "⭐⭐⭐⭐ A Sudden Trial",
            "⭐⭐⭐⭐ I Can't Just Lose, Can I?",
            "⭐⭐⭐⭐ Blowing In The Evening Breeze",
            "⭐⭐⭐⭐ Words Of Encouragement",
            "⭐⭐ Survival Challenge!",
            "⭐⭐⭐⭐ Brilliance At Twilight",
            "⭐⭐⭐⭐ Appreciating That Spirit",
            "⭐⭐ Rainbow☆Cast",
            "⭐⭐⭐⭐ Endless Imagination & Challenges",
            "⭐⭐⭐⭐ Longing for the Old Days",
            "⭐⭐⭐⭐ Backstage Alchemist",
            "⭐⭐⭐⭐ Fantastic Planner",
            "⭐⭐⭐ Runaway Thought Process",
            "⭐⭐⭐⭐ The Fire Within",
            "⭐⭐ Beastly Madness",
            "⭐⭐⭐ Sound Sleep",
            "⭐⭐⭐⭐ Unexpected Happenings",
            "⭐⭐⭐ Evasive Entertainer",
            "⭐⭐ Wonderlands x Showtime",
            "⭐ Carefree Prodigy",
        ];
        const KANADE_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/c/cd/Happy_Birthday%21%21_2026_%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20260205150022",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4d/Happy_Birthday%21%21_2025_%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20250209154738",
            "https://static.wikia.nocookie.net/projectsekai/images/8/83/Happy_Birthday%21%21_2024_%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20240209150238",
            "https://static.wikia.nocookie.net/projectsekai/images/a/aa/Happy_Birthday%21%21_2023_%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20230209151540",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a2/Happy_Birthday%21%21_%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20220209151459",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bb/At_The_End_Of_Darkness_T.png/revision/latest/scale-to-width-down/800?cb=20261031030025",
            "https://static.wikia.nocookie.net/projectsekai/images/5/57/Shadow_Shadow_%28Card%29.png/revision/latest/scale-to-width-down/800?cb=20260903061753",
            "https://static.wikia.nocookie.net/projectsekai/images/2/25/Speed_Beyond_Expectation%21%3F_T.png/revision/latest/scale-to-width-down/800?cb=20260709060051",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e5/Once_It_Takes_Shape.png/revision/latest/scale-to-width-down/800?cb=20260531061617",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Do_You_Have_Enough_Energy%3F_T.png/revision/latest/scale-to-width-down/800?cb=20260418031553",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d8/Morning_Sun_And_Cocoa_T.png/revision/latest/scale-to-width-down/800?cb=20260320030028",
            "https://static.wikia.nocookie.net/projectsekai/images/9/96/Invitation_Of_Gratitude.png/revision/latest/scale-to-width-down/800?cb=20260228061427",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f4/Throbbing_Chest_T.png/revision/latest/scale-to-width-down/800?cb=20260111030034",
            "https://static.wikia.nocookie.net/projectsekai/images/d/da/Unique_Perspective_T.png/revision/latest/scale-to-width-down/800?cb=20251031030421",
            "https://static.wikia.nocookie.net/projectsekai/images/4/41/Clothes_That_Catch_My_Eye%3F_T.png/revision/latest/scale-to-width-down/800?cb=20250822060100",
            "https://static.wikia.nocookie.net/projectsekai/images/7/73/Between_Classes_T.png/revision/latest/scale-to-width-down/800?cb=20250609030223",
            "https://static.wikia.nocookie.net/projectsekai/images/2/27/Vacant_Room_T.png/revision/latest/scale-to-width-down/800?cb=20250430030401",
            "https://static.wikia.nocookie.net/projectsekai/images/1/18/Unformed_Sound_T.png/revision/latest/scale-to-width-down/800?cb=20250320030026",
            "https://static.wikia.nocookie.net/projectsekai/images/d/dc/The_Stranger_In_The_Mirror_T.png/revision/latest/scale-to-width-down/800?cb=20250121030256",
            "https://static.wikia.nocookie.net/projectsekai/images/7/76/Let%27s_Enjoy_The_Movie%21_%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20250117204911",
            "https://static.wikia.nocookie.net/projectsekai/images/8/83/In_The_Dark_T.png/revision/latest/scale-to-width-down/800?cb=20241130112125",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bf/We%27re_Forgetting_Something.png/revision/latest/scale-to-width-down/800?cb=20241225231536",
            "https://static.wikia.nocookie.net/projectsekai/images/c/ca/Mouthpiece_Challenge%21_T.png/revision/latest/scale-to-width-down/800?cb=20240809030832",
            "https://static.wikia.nocookie.net/projectsekai/images/6/60/Memories_Reclaimed_T.png/revision/latest/scale-to-width-down/800?cb=20240630030117",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1f/Wishing_Her_A_Restful_Night.png/revision/latest/scale-to-width-down/800?cb=20240620061523",
            "https://static.wikia.nocookie.net/projectsekai/images/0/07/Early_Morning_Struggles_T.png/revision/latest/scale-to-width-down/800?cb=20240410115128",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e3/A_Cup_For_You_T.png/revision/latest/scale-to-width-down/800?cb=20240229040439",
            "https://static.wikia.nocookie.net/projectsekai/images/9/96/Memory_Of_A_Warm_Melody_T.png/revision/latest/scale-to-width-down/800?cb=20231220071311",
            "https://static.wikia.nocookie.net/projectsekai/images/0/02/Featuring_Marumofubiyori.png/revision/latest/scale-to-width-down/800?cb=20231205043853",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6d/Seeing_Her_In_A_Child_T.png/revision/latest/scale-to-width-down/800?cb=20231111125225",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8c/Ceremony_In_The_Classroom_T.png/revision/latest/scale-to-width-down/800?cb=20230930062116",
            "https://static.wikia.nocookie.net/projectsekai/images/6/66/Brand_New_Style_%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20230930030729",
            "https://static.wikia.nocookie.net/projectsekai/images/1/12/I%27m_Here%2C_My_Friend_T.png/revision/latest/scale-to-width-down/800?cb=20230711030020",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a2/She_Who_Brings_Me_Warmth_T.png/revision/latest/scale-to-width-down/800?cb=20230531030036",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9e/Burning_Resolve_T.png/revision/latest/scale-to-width-down/800?cb=20230321030025",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b8/Thinking_Of_Who_It%27s_For_T.png/revision/latest/scale-to-width-down/800?cb=20230131030320",
            "https://static.wikia.nocookie.net/projectsekai/images/5/51/The_Best_Specialty_Shop_In_Town_T.png/revision/latest/scale-to-width-down/800?cb=20221120030045",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9f/Guiding_Encounters.png/revision/latest/scale-to-width-down/800?cb=20220909131932",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b8/Squinting_At_The_Sunlight_T.png/revision/latest/scale-to-width-down/800?cb=20220820030226",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b7/With_This_Pitch...%21_T.png/revision/latest/scale-to-width-down/800?cb=20220630031011",
            "https://static.wikia.nocookie.net/projectsekai/images/3/34/To_Not_Let_Go_Of_That_Hand.png/revision/latest/scale-to-width-down/800?cb=20220610072210",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b8/When_The_Sound_Becomes_Clear_T.png/revision/latest/scale-to-width-down/800?cb=20220320070913",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5c/Faintly_Glowing_Elpis_T.png/revision/latest/scale-to-width-down/800?cb=20220121202110",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b2/The_Usual_Ramen_T.png/revision/latest/scale-to-width-down/800?cb=20211130074427",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d2/What_The_Hanged_Girl_Saw_T.png/revision/latest/scale-to-width-down/800?cb=20211031112242",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3a/The_World_Shown_Through_Music_T.png/revision/latest/scale-to-width-down/800?cb=20211001232723",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ee/Awkward_Tea_Time.png/revision/latest/scale-to-width-down/800?cb=20210922232925",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e7/Flowerbed_of_Memories_T.png/revision/latest/scale-to-width-down/800?cb=20210621063355",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e0/Ephemerality_And_Beauty_T.png/revision/latest/scale-to-width-down/800?cb=20210411060033",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ed/This_Spring%2C_With_You....png/revision/latest/scale-to-width-down/800?cb=20210403024242",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bc/The_Dream_I_Saw_Will_One_Day_T.png/revision/latest/scale-to-width-down/800?cb=20210403030456",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c7/From_Feeling_To_Melody_T.png/revision/latest/scale-to-width-down/800?cb=20210218063722",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ed/Lifelike_T.png/revision/latest/scale-to-width-down/800?cb=20201029102916",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f4/Beyond_The_Screen..._T.png/revision/latest/scale-to-width-down/800?cb=20220522162122",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9c/25-ji%2C_Nightcord_de._%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20250910205419",
            "https://static.wikia.nocookie.net/projectsekai/images/7/77/Loved_By_Music.png/revision/latest/scale-to-width-down/800?cb=20230807100059",
        ];
        const KANADE_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐⭐ At The End Of Darkness",
            "⭐⭐⭐⭐ Shadow Shadow",
            "⭐⭐⭐ Speed Beyond Expectation!?",
            "⭐⭐ Once It Takes Shape",
            "⭐⭐⭐⭐ Do You Have Enough Energy?",
            "⭐⭐⭐⭐ Morning Sun And Cocoa",
            "⭐⭐ Invitation Of Gratitude",
            "⭐⭐⭐⭐ Throbbing Chest",
            "⭐⭐⭐⭐ Unique Perspective",
            "⭐⭐⭐ Clothes That Catch My Eye?",
            "⭐⭐⭐⭐ Between Classes",
            "⭐⭐⭐⭐ Vacant Room",
            "⭐⭐⭐⭐ Unformed Sound",
            "⭐⭐⭐⭐ The Stranger In The Mirror",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐ In The Dark",
            "⭐⭐ We're Forgetting Something",
            "⭐⭐⭐⭐ Mouthpiece Challenge!",
            "⭐⭐⭐⭐ Memories Reclaimed",
            "⭐⭐ Wishing Her A Restful Night",
            "⭐⭐⭐ Early Morning Struggles",
            "⭐⭐⭐⭐ A Cup For You",
            "⭐⭐⭐⭐ Memory Of A Warm Melody",
            "⭐⭐ Featuring Marumofubiyori",
            "⭐⭐⭐⭐ Seeing Her In A Child",
            "⭐⭐⭐⭐ Ceremony In The Classroom",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐⭐ I'm Here, My Friend",
            "⭐⭐⭐⭐ She Who Brings Me Warmth",
            "⭐⭐⭐⭐ Burning Resolve",
            "⭐⭐⭐⭐ Thinking Of Who It's For",
            "⭐⭐⭐⭐ The Best Specialty Shop In Town",
            "⭐⭐ Guiding Encounters",
            "⭐⭐⭐⭐ Squinting At The Sunlight",
            "⭐⭐⭐⭐ With This Pitch...!",
            "⭐⭐ To Not Let Go Of That Hand",
            "⭐⭐⭐⭐ When The Sound Becomes Clear",
            "⭐⭐⭐⭐ Faintly Glowing Elpis",
            "⭐⭐⭐ The Usual Ramen",
            "⭐⭐⭐⭐ What The Hanged Girl Saw",
            "⭐⭐⭐ The World Shown Through Music",
            "⭐⭐ Awkward Tea Time",
            "⭐⭐⭐⭐ Flowerbed of Memories",
            "⭐⭐⭐ Ephemerality And Beauty",
            "⭐⭐ This Spring, With You...",
            "⭐⭐⭐⭐ The Dream I Saw Will One Day",
            "⭐⭐⭐⭐ From Feeling To Melody",
            "⭐⭐⭐⭐ Lifelike",
            "⭐⭐⭐ Beyond The Screen...",
            "⭐⭐ 25-ji, Nightcord de.",
            "⭐ Loved By Music",
        ];
        const MAFUYU_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/9/9f/Happy_Birthday%21%21_2026_%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20260122184707",
            "https://static.wikia.nocookie.net/projectsekai/images/9/90/Happy_Birthday%21%21_2025_%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20250126150006",
            "https://static.wikia.nocookie.net/projectsekai/images/1/16/Happy_Birthday%21%21_2024_%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20240126150640",
            "https://static.wikia.nocookie.net/projectsekai/images/9/98/Happy_Birthday%21%21_2023_%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20230127000625",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1a/Happy_Birthday%21%21_%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20220126151319",
            "https://static.wikia.nocookie.net/projectsekai/images/7/75/A_Little_Bit_Of_Warmth_T.png/revision/latest/scale-to-width-down/800?cb=20261031030026",
            "https://static.wikia.nocookie.net/projectsekai/images/5/52/Tracing_Memories_With_My_Fingertips_T.png/revision/latest/scale-to-width-down/800?cb=20260709030048",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5a/A_Smile_Revealed_In_The_Rain_T.png/revision/latest/scale-to-width-down/800?cb=20260608032925",
            "https://static.wikia.nocookie.net/projectsekai/images/2/28/Because_You_Found_Me_T.png/revision/latest/scale-to-width-down/800?cb=20260330033540",
            "https://static.wikia.nocookie.net/projectsekai/images/7/79/Understanding_Because_Of_Miku_T.png/revision/latest/scale-to-width-down/800?cb=20260320062136",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e7/A_Memory_In_My_Hand_T.png/revision/latest/scale-to-width-down/800?cb=20251210030046",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4e/Responding_To_An_All-Nighter.png/revision/latest/scale-to-width-down/800?cb=20251031095513",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a3/Finding_A_Way_To_Repay.png/revision/latest/scale-to-width-down/800?cb=20250822060051",
            "https://static.wikia.nocookie.net/projectsekai/images/7/72/A_Pair_Of_Smiles_T.png/revision/latest/scale-to-width-down/800?cb=20250609030222",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d2/A_Period_Of_Warmth_T.png/revision/latest/scale-to-width-down/800?cb=20250430030403",
            "https://static.wikia.nocookie.net/projectsekai/images/1/15/Desolate_Kitchen_T.png/revision/latest/scale-to-width-down/800?cb=20250320030054",
            "https://static.wikia.nocookie.net/projectsekai/images/b/bf/In_A_Silent_Library_T.png/revision/latest/scale-to-width-down/800?cb=20250131030349",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5e/Let%27s_Enjoy_The_Movie%21_%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20250117204911",
            "https://static.wikia.nocookie.net/projectsekai/images/0/07/Delayed_Reunion.png/revision/latest/scale-to-width-down/800?cb=20241130111832",
            "https://static.wikia.nocookie.net/projectsekai/images/1/11/Tasting_Some_Serious_Squid_T.png/revision/latest/scale-to-width-down/800?cb=20241012095623",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8b/Cat-Eared_Guide_T.png/revision/latest/scale-to-width-down/800?cb=20240831030233",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ad/Ticket_Serendipity_T.png/revision/latest/scale-to-width-down/800?cb=20240809065120",
            "https://static.wikia.nocookie.net/projectsekai/images/d/db/A_Warm_Hand_T.png/revision/latest/scale-to-width-down/800?cb=20240620041303",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6e/Leisurely_Preparations_T.png/revision/latest/scale-to-width-down/800?cb=20240410115707",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c0/Bubbles_Of_Solace_T.png/revision/latest/scale-to-width-down/800?cb=20240229040813",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1f/Stretch_Our_Legs_A_Little_T.png/revision/latest/scale-to-width-down/800?cb=20231231180825",
            "https://static.wikia.nocookie.net/projectsekai/images/0/03/The_Truth_Comes_Out_T.png/revision/latest/scale-to-width-down/800?cb=20231220071345",
            "https://static.wikia.nocookie.net/projectsekai/images/d/df/Featuring_Cogimyun.png/revision/latest/scale-to-width-down/800?cb=20231205044238",
            "https://static.wikia.nocookie.net/projectsekai/images/0/00/Like_A_Heart_In_My_Hands_T.png/revision/latest/scale-to-width-down/800?cb=20231111125518",
            "https://static.wikia.nocookie.net/projectsekai/images/9/90/Brand_New_Style_%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20230930030729",
            "https://static.wikia.nocookie.net/projectsekai/images/1/19/How_I_Really_Feel_T.png/revision/latest/scale-to-width-down/800?cb=20230711030040",
            "https://static.wikia.nocookie.net/projectsekai/images/0/04/A_Time_Of_Rest_T.png/revision/latest/scale-to-width-down/800?cb=20230630070514",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5e/Walls_Closing_In_T.png/revision/latest/scale-to-width-down/800?cb=20230430030034",
            "https://static.wikia.nocookie.net/projectsekai/images/3/39/Unstoppable_Feelings.png/revision/latest/scale-to-width-down/800?cb=20230321070817",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d8/A_Stillness_Only_You_Know_T.png/revision/latest/scale-to-width-down/800?cb=20221221030009",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b4/A_Somewhat_Different_Dinner_Table_T.png/revision/latest/scale-to-width-down/800?cb=20221120030056",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5a/Gentle_Magic_Words_T.png/revision/latest/scale-to-width-down/800?cb=20220930030137",
            "https://static.wikia.nocookie.net/projectsekai/images/4/45/Distant_Warmth_T.png/revision/latest/scale-to-width-down/800?cb=20220820030215",
            "https://static.wikia.nocookie.net/projectsekai/images/a/ac/In_The_Warmth_Of_Glowing_Dusk_T.png/revision/latest/scale-to-width-down/800?cb=20220610030352",
            "https://static.wikia.nocookie.net/projectsekai/images/1/17/Colorful_Recollection_T.png/revision/latest/scale-to-width-down/800?cb=20220320071009",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7d/Elpis_At_The_Depths_Of_Despair_T.png/revision/latest/scale-to-width-down/800?cb=20220121202050",
            "https://static.wikia.nocookie.net/projectsekai/images/8/87/Under_The_First_Snow_T.png/revision/latest/scale-to-width-down/800?cb=20211130074053",
            "https://static.wikia.nocookie.net/projectsekai/images/5/54/The_Staff_Of_Guidance.png/revision/latest/scale-to-width-down/800?cb=20211031112422",
            "https://static.wikia.nocookie.net/projectsekai/images/b/ba/Memories_Of_Warm_Affection_T.png/revision/latest/scale-to-width-down/800?cb=20210922234155",
            "https://static.wikia.nocookie.net/projectsekai/images/9/91/Looking_Up_At_The_Same_Moon.png/revision/latest/scale-to-width-down/800?cb=20210831124654",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a2/Break_Into_A_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20210621062631",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7b/Encounter_At_A_Closed_School.png/revision/latest/scale-to-width-down/800?cb=20210411060041",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c8/Dive_Into_Me_T.png/revision/latest/scale-to-width-down/800?cb=20210403030859",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0c/Thrown_Words_T.png/revision/latest/scale-to-width-down/800?cb=20210218063542",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7c/All_I_Can_Do_Is_Watch_Over.png/revision/latest/scale-to-width-down/800?cb=20260111060156",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a0/Super_Exciting_Three-Legged_Race%3F_T.png/revision/latest/scale-to-width-down/800?cb=20201110072041",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e2/Captive_Masquerade_T.png/revision/latest/scale-to-width-down/800?cb=20201104115941",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d7/The_%22Good%22_Me_T.png/revision/latest/scale-to-width-down/800?cb=20220522162247",
            "https://static.wikia.nocookie.net/projectsekai/images/1/13/25-ji%2C_Nightcord_de._%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20220522153348",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5b/The_Honor_Student.png/revision/latest/scale-to-width-down/800?cb=20230807083920",
        ];
        const MAFUYU_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐⭐ A Little Bit Of Warmth",
            "⭐⭐⭐⭐ Tracing Memories With My Fingertips",
            "⭐⭐⭐⭐ A Smile Revealed In The Rain",
            "⭐⭐⭐⭐ Because You Found Me",
            "⭐⭐⭐ Understanding Because Of Miku",
            "⭐⭐⭐⭐ A Memory In My Hand",
            "⭐⭐ Responding To An All-Nighter",
            "⭐⭐ Finding A Way To Repay",
            "⭐⭐⭐⭐ A Pair Of Smiles",
            "⭐⭐⭐⭐ A Period Of Warmth",
            "⭐⭐⭐⭐ Desolate Kitchen",
            "⭐⭐⭐⭐ In A Silent Library",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐ Delayed Reunion",
            "⭐⭐⭐ Tasting Some Serious Squid",
            "⭐⭐⭐⭐ Cat-Eared Guide",
            "⭐⭐⭐ Ticket Serendipity",
            "⭐⭐⭐⭐ A Warm Hand",
            "⭐⭐⭐⭐ Leisurely Preparations",
            "⭐⭐⭐⭐ Bubbles Of Solace",
            "⭐⭐⭐ Stretch Our Legs A Little",
            "⭐⭐⭐⭐ The Truth Comes Out",
            "⭐⭐ Featuring Cogimyun",
            "⭐⭐⭐⭐ Like A Heart In My Hands",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐⭐ How I Really Feel",
            "⭐⭐⭐ A Time Of Rest",
            "⭐⭐⭐⭐ Walls Closing In",
            "⭐⭐ Unstoppable Feelings",
            "⭐⭐⭐⭐ A Stillness Only You Know",
            "⭐⭐⭐⭐ A Somewhat Different Dinner Table",
            "⭐⭐⭐⭐ Gentle Magic Words",
            "⭐⭐⭐⭐ Distant Warmth",
            "⭐⭐⭐⭐ In The Warmth Of Glowing Dusk",
            "⭐⭐⭐ Colorful Recollection",
            "⭐⭐⭐⭐ Elpis At The Depths Of Despair",
            "⭐⭐⭐⭐ Under The First Snow",
            "⭐⭐ The Staff Of Guidance",
            "⭐⭐⭐⭐ Memories Of Warm Affection",
            "⭐⭐ Looking Up At The Same Moon",
            "⭐⭐⭐⭐ Break Into A Smile",
            "⭐⭐ Encounter At A Closed School",
            "⭐⭐⭐⭐ Dive Into Me",
            "⭐⭐⭐⭐ Thrown Words",
            "⭐⭐ All I Can Do Is Watch Over",
            "⭐⭐⭐ Super Exciting Three-Legged Race?",
            "⭐⭐⭐⭐ Captive Masquerade",
            "⭐⭐⭐ The \"Good\" Me",
            "⭐⭐ 25-ji, Nightcord de.",
            "⭐ The Honor Student",
        ];
        const ENA_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/e/ef/Happy_Birthday%21%21_2026_%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20260425154925",
            "https://static.wikia.nocookie.net/projectsekai/images/8/88/Happy_Birthday%21%21_2025_%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20250429150013",
            "https://static.wikia.nocookie.net/projectsekai/images/3/34/Happy_Birthday%21%21_2024_%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20240429183552",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cf/Happy_Birthday%21%21_2023_%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20230430012121",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f5/Happy_Birthday%21%21_%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20220429151304",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7b/Keeping_One%27s_Resolve_in_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20261031104729",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8e/A_Message_For_The_Future_T.png/revision/latest/scale-to-width-down/800?cb=20260930031409",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9f/The_Things_I_Couldn%27t_Say_Back_Then_T.png/revision/latest/scale-to-width-down/800?cb=20260817032533",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5c/Flowers_Blooming_In_Indigo_T.png/revision/latest/scale-to-width-down/800?cb=20260709030022",
            "https://static.wikia.nocookie.net/projectsekai/images/3/33/A_Rare_Duo.png/revision/latest/scale-to-width-down/800?cb=20260320060730",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6f/An_Echoing_Lullaby_In_The_Nightmare_World_T.png/revision/latest/scale-to-width-down/800?cb=20260228030817",
            "https://static.wikia.nocookie.net/projectsekai/images/6/68/The_Windowsill_At_Dusk_T.png/revision/latest/scale-to-width-down/800?cb=20260111030034",
            "https://static.wikia.nocookie.net/projectsekai/images/5/58/Breaking_Free_Of_My_Limits_T.png/revision/latest/scale-to-width-down/800?cb=20251031030419",
            "https://static.wikia.nocookie.net/projectsekai/images/2/27/An_Overwhelming_Welcome%21_T.png/revision/latest/scale-to-width-down/800?cb=20250822030019",
            "https://static.wikia.nocookie.net/projectsekai/images/0/06/That_Drawing%2C_Together_T.png/revision/latest/scale-to-width-down/800?cb=20250707030154",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d6/You_Never_Fail_T.png/revision/latest/scale-to-width-down/800?cb=20250609030223",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4a/Matching_Bracelets.png/revision/latest/scale-to-width-down/800?cb=20250430111224",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f7/A_Bag_Full_Of_Care_T.png/revision/latest/scale-to-width-down/800?cb=20250320030122",
            "https://static.wikia.nocookie.net/projectsekai/images/8/82/Let%27s_Enjoy_The_Movie%21_%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20250117204911",
            "https://static.wikia.nocookie.net/projectsekai/images/6/69/The_Year_Starts_With_25-00.png/revision/latest/scale-to-width-down/800?cb=20241231060257",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c9/What_Wounds_Can%27t_Break_T.png/revision/latest/scale-to-width-down/800?cb=20241130030229",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4e/In_Excruciating_Twilight_T.png/revision/latest/scale-to-width-down/800?cb=20241012091014",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0b/Restock_Time%21_T.png/revision/latest/scale-to-width-down/800?cb=20240930060225",
            "https://static.wikia.nocookie.net/projectsekai/images/3/3f/Evident_Emotion_%26_Effort_T.png/revision/latest/scale-to-width-down/800?cb=20240620061417",
            "https://static.wikia.nocookie.net/projectsekai/images/2/24/Secondhand_Ticket.png/revision/latest/scale-to-width-down/800?cb=20240531071253",
            "https://static.wikia.nocookie.net/projectsekai/images/8/8b/The_Emotions_In_The_Art_T.png/revision/latest/scale-to-width-down/800?cb=20240410115948",
            "https://static.wikia.nocookie.net/projectsekai/images/4/41/Luxury_Makeup_Session_T.png/revision/latest/scale-to-width-down/800?cb=20240131105207",
            "https://static.wikia.nocookie.net/projectsekai/images/f/fd/Gloomy_Afternoon_T.png/revision/latest/scale-to-width-down/800?cb=20231220071439",
            "https://static.wikia.nocookie.net/projectsekai/images/d/df/Featuring_KUROMI_T.png/revision/latest/scale-to-width-down/800?cb=20231205054538",
            "https://static.wikia.nocookie.net/projectsekai/images/9/99/Enjoyable_Afternoon%2C_Uncertain_Future_T.png/revision/latest/scale-to-width-down/800?cb=20231111125552",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2e/Brand_New_Style_%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20230930030729",
            "https://static.wikia.nocookie.net/projectsekai/images/6/62/A_Shadow_Out_Of_Sight_T.png/revision/latest/scale-to-width-down/800?cb=20230711030009",
            "https://static.wikia.nocookie.net/projectsekai/images/f/f5/Frustration%2C_Regret_and_Gratitude.png/revision/latest/scale-to-width-down/800?cb=20230819021012",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d6/Turn_Feelings_Into_Art_T.png/revision/latest/scale-to-width-down/800?cb=20230330045703",
            "https://static.wikia.nocookie.net/projectsekai/images/d/dd/Peaceful_Moments%2C_If_Nothing_Else_T.png/revision/latest/scale-to-width-down/800?cb=20230321030012",
            "https://static.wikia.nocookie.net/projectsekai/images/6/64/Regretful_Pentimento_T.png/revision/latest/scale-to-width-down/800?cb=20221231030022",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e5/I_Want_To_Capture_That_Expression_T.png/revision/latest/scale-to-width-down/800?cb=20221120030109",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5d/The_Animal_From_My_Memory_T.png/revision/latest/scale-to-width-down/800?cb=20220909031425",
            "https://static.wikia.nocookie.net/projectsekai/images/5/58/I_Want_To_Make_Something_Good_T.png/revision/latest/scale-to-width-down/800?cb=20220820060744",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6b/This_Claw%27s_Too_Weak%21_T.png/revision/latest/scale-to-width-down/800?cb=20220630031947",
            "https://static.wikia.nocookie.net/projectsekai/images/8/88/The_Best_Angle_For_The_Perfect_Pic_T.png/revision/latest/scale-to-width-down/800?cb=20230816090442",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ef/Behind_The_Scenes_At_The_Sports_Festival.png/revision/latest/scale-to-width-down/800?cb=20220510042816",
            "https://static.wikia.nocookie.net/projectsekai/images/8/86/Through_Pain_And_Misery_T.png/revision/latest/scale-to-width-down/800?cb=20220320070848",
            "https://static.wikia.nocookie.net/projectsekai/images/6/65/Creating_Something_Worth_Seeing_T.png/revision/latest/scale-to-width-down/800?cb=20220121202010",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Hermit_Searcher_T.png/revision/latest/scale-to-width-down/800?cb=20211031112131",
            "https://static.wikia.nocookie.net/projectsekai/images/5/59/A_Cancelled_Message_T.png/revision/latest/scale-to-width-down/800?cb=20210922233522",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1d/Distant_Summer_Festival_T.png/revision/latest/scale-to-width-down/800?cb=20210720135529",
            "https://static.wikia.nocookie.net/projectsekai/images/9/90/Please%2C_Put_It_Into_Words.png/revision/latest/scale-to-width-down/800?cb=20210621062817",
            "https://static.wikia.nocookie.net/projectsekai/images/7/78/Outstretched_Hand_T.png/revision/latest/scale-to-width-down/800?cb=20210510062103",
            "https://static.wikia.nocookie.net/projectsekai/images/9/95/Mystery_Tour_Baptism%3F_T.png/revision/latest/scale-to-width-down/800?cb=20210411070737",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6b/I_Don%27t_Want_To_Give_Up_T.png/revision/latest/scale-to-width-down/800?cb=20210218063246",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b5/New_Year%27s_At_The_Shinonomes_T.png/revision/latest/scale-to-width-down/800?cb=20221124015335",
            "https://static.wikia.nocookie.net/projectsekai/images/9/92/Marionette_Dress.png/revision/latest/scale-to-width-down/800?cb=20201104120624",
            "https://static.wikia.nocookie.net/projectsekai/images/5/52/The_Best_Angle_T.png/revision/latest/scale-to-width-down/800?cb=20220522162419",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cf/25-ji%2C_Nightcord_de._%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20220522153437",
            "https://static.wikia.nocookie.net/projectsekai/images/e/eb/Social_Media_Obsessed_Artist.png/revision/latest/scale-to-width-down/800?cb=20230807095932",
        ];
        const ENA_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐⭐ Keeping One's Resolve in Heart",
            "⭐⭐⭐⭐ A Message For The Future",
            "⭐⭐⭐⭐ The Things I Couldn't Say Back Then",
            "⭐⭐⭐⭐ Flowers Blooming In Indigo",
            "⭐⭐ A Rare Duo",
            "⭐⭐⭐⭐ An Echoing Lullaby In The Nightmare World",
            "⭐⭐⭐⭐ The Windowsill At Dusk",
            "⭐⭐⭐⭐ Breaking Free Of My Limits",
            "⭐⭐⭐⭐ An Overwhelming Welcome!",
            "⭐⭐⭐⭐ That Drawing, Together",
            "⭐⭐⭐⭐ You Never Fail",
            "⭐⭐ Matching Bracelets",
            "⭐⭐⭐⭐ A Bag Full Of Care",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐ The Year Starts With 25:00",
            "⭐⭐⭐⭐ What Wounds Can't Break",
            "⭐⭐⭐⭐ In Excruciating Twilight",
            "⭐⭐⭐ Restock Time!",
            "⭐⭐⭐ Evident Emotion & Effort",
            "⭐⭐ Secondhand Ticket",
            "⭐⭐⭐⭐ The Emotions In The Art",
            "⭐⭐⭐⭐ Luxury Makeup Session",
            "⭐⭐⭐ Gloomy Afternoon",
            "⭐⭐⭐⭐ Featuring KUROMI",
            "⭐⭐⭐⭐ Enjoyable Afternoon, Uncertain Future",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐⭐ A Shadow Out Of Sight",
            "⭐⭐ Frustration, Regret and Gratitude",
            "⭐⭐⭐⭐ Turn Feelings Into Art",
            "⭐⭐⭐⭐ Peaceful Moments, If Nothing Else",
            "⭐⭐⭐⭐ Regretful Pentimento",
            "⭐⭐⭐⭐ I Want To Capture That Expression",
            "⭐⭐⭐⭐ The Animal From My Memory",
            "⭐⭐⭐ I Want To Make Something Good",
            "⭐⭐⭐⭐ This Claw's Too Weak!",
            "⭐⭐⭐ The Best Angle For The Perfect Pic",
            "⭐⭐ Behind The Scenes At The Sports Festival",
            "⭐⭐⭐⭐ Through Pain And Misery",
            "⭐⭐⭐ Creating Something Worth Seeing",
            "⭐⭐⭐⭐ Hermit Searcher",
            "⭐⭐⭐ A Cancelled Message",
            "⭐⭐⭐⭐ Distant Summer Festival",
            "⭐⭐ Please, Put It Into Words",
            "⭐⭐⭐⭐ Outstretched Hand",
            "⭐⭐⭐⭐ Mystery Tour Baptism?",
            "⭐⭐⭐⭐ I Don't Want To Give Up",
            "⭐⭐⭐⭐ New Year's At The Shinonomes",
            "⭐⭐ Marionette Dress",
            "⭐⭐⭐ The Best Angle",
            "⭐⭐ 25-ji, Nightcord de.",
            "⭐ Social Media Obsessed Artist",
        ];
        const MIZUKI_IMAGES: &[&str] = &[
            "https://static.wikia.nocookie.net/projectsekai/images/3/33/Happy_Birthday%21%21_2026_%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20260822150227",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Happy_Birthday%21%21_2025_%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20250826153012",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ea/Happy_Birthday%21%21_2024_%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20240826153151",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c3/Happy_Birthday%21%21_2023_%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20230826182046",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4d/Happy_Birthday%21%21_%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20220826202707",
            "https://static.wikia.nocookie.net/projectsekai/images/5/55/Balancing_Studies_And_Fun.png/revision/latest/scale-to-width-down/800?cb=20261031104759",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a2/Overlapping_Thoughts_From_The_Past_T.png/revision/latest/scale-to-width-down/800?cb=20260719031250",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a4/No_Matter_Where%2C_If_We%27re_Together.png/revision/latest/scale-to-width-down/800?cb=20260709060112",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5e/A_Little_Time_With_A_Little_You_T.png/revision/latest/scale-to-width-down/800?cb=20260531030131",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ee/Struggles_Of_Making_My_Own_Clothes_T.png/revision/latest/scale-to-width-down/800?cb=20260320030026",
            "https://static.wikia.nocookie.net/projectsekai/images/6/69/Fun_Time_Probing_At_One%27s_Mind_T.png/revision/latest/scale-to-width-down/800?cb=20260131045437",
            "https://static.wikia.nocookie.net/projectsekai/images/4/47/Sensing_The_Turbulence_T.png/revision/latest/scale-to-width-down/800?cb=20260111060215",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c3/Big_Smile_Live_On_Camera%21_T.png/revision/latest/scale-to-width-down/800?cb=20250930030059",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5c/Featuring_Lovelitchi.png/revision/latest/scale-to-width-down/800?cb=20250919044210",
            "https://static.wikia.nocookie.net/projectsekai/images/5/50/Designing_My_Own_Tomorrow_T.png/revision/latest/scale-to-width-down/800?cb=20250822030016",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0a/Cuteness_For_You_T.png/revision/latest/scale-to-width-down/800?cb=20250609030226",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ed/To_Be_There_With_You_T.png/revision/latest/scale-to-width-down/800?cb=20250430111246",
            "https://static.wikia.nocookie.net/projectsekai/images/0/07/A_Party_With_Everyone.png/revision/latest/scale-to-width-down/800?cb=20250320060013",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4d/Peace_And_Donuts%21_T.png/revision/latest/scale-to-width-down/800?cb=20250310030035",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d8/Embroidery_Enjoyment_T.png/revision/latest/scale-to-width-down/800?cb=20250131060134",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c3/Let%27s_Enjoy_The_Movie%21_%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20250117204914",
            "https://static.wikia.nocookie.net/projectsekai/images/0/0d/Cascading_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20241130030228",
            "https://static.wikia.nocookie.net/projectsekai/images/b/ba/It%27s_All_Over_T.png/revision/latest/scale-to-width-down/800?cb=20241012090853",
            "https://static.wikia.nocookie.net/projectsekai/images/4/41/For_A_Jolly_Test_Of_Courage%21.png/revision/latest/scale-to-width-down/800?cb=20240831061715",
            "https://static.wikia.nocookie.net/projectsekai/images/e/e9/Wanted_To_Say_It_In_Person_T.png/revision/latest/scale-to-width-down/800?cb=20240620040835",
            "https://static.wikia.nocookie.net/projectsekai/images/9/92/The_Flavor_You_Deserve.png/revision/latest/scale-to-width-down/800?cb=20250410121324",
            "https://static.wikia.nocookie.net/projectsekai/images/d/d1/Encouraged_By_Kindness_T.png/revision/latest/scale-to-width-down/800?cb=20240102193936",
            "https://static.wikia.nocookie.net/projectsekai/images/5/5d/Featuring_BONBONRIBBON.png/revision/latest/scale-to-width-down/800?cb=20231205044319",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9c/You_Gotta_Come_With_Me%21_T.png/revision/latest/scale-to-width-down/800?cb=20231111125612",
            "https://static.wikia.nocookie.net/projectsekai/images/7/71/Brand_New_Style_%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20230930030729",
            "https://static.wikia.nocookie.net/projectsekai/images/2/2e/A_Detour_With_You_T.png/revision/latest/scale-to-width-down/800?cb=20230920031426",
            "https://static.wikia.nocookie.net/projectsekai/images/2/27/Perfect_Presentation%21_T.png/revision/latest/scale-to-width-down/800?cb=20230731030022",
            "https://static.wikia.nocookie.net/projectsekai/images/4/4c/An_Awaited_Notification_T.png/revision/latest/scale-to-width-down/800?cb=20230711071016",
            "https://static.wikia.nocookie.net/projectsekai/images/1/19/Putting_A_Name_To_The_Face.png/revision/latest/scale-to-width-down/800?cb=20230531104120",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1c/What_I%27ve_Learned_T.png/revision/latest/scale-to-width-down/800?cb=20230430030046",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ec/Retail_Therapy_T.png/revision/latest/scale-to-width-down/800?cb=20230321210307",
            "https://static.wikia.nocookie.net/projectsekai/images/c/c0/Solitude_Utopia_T.png/revision/latest/scale-to-width-down/800?cb=20221231030010",
            "https://static.wikia.nocookie.net/projectsekai/images/7/7d/I%27ll_Go_Ask_Li%27l_Bro_Too%21_T.png/revision/latest/scale-to-width-down/800?cb=20221120124345",
            "https://static.wikia.nocookie.net/projectsekai/images/2/27/What_Gave_Me_Courage_T.png/revision/latest/scale-to-width-down/800?cb=20220820030238",
            "https://static.wikia.nocookie.net/projectsekai/images/7/73/Don%27t_Be_Scared_T.png/revision/latest/scale-to-width-down/800?cb=20220610030341",
            "https://static.wikia.nocookie.net/projectsekai/images/7/75/Smell_You_Later%21_T.png/revision/latest/scale-to-width-down/800?cb=20220510030642",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a4/A_Night_With_Just_The_Three_Of_Us.png/revision/latest/scale-to-width-down/800?cb=20220320071019",
            "https://static.wikia.nocookie.net/projectsekai/images/7/76/Making_Chocolates_With_Children_T.png/revision/latest/scale-to-width-down/800?cb=20220329200531",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9a/After_Parties_That_Became_A_Regular_Thing_T.png/revision/latest/scale-to-width-down/800?cb=20220121202030",
            "https://static.wikia.nocookie.net/projectsekai/images/9/90/Reverse_Hermit_T.png/revision/latest/scale-to-width-down/800?cb=20211031111824",
            "https://static.wikia.nocookie.net/projectsekai/images/e/ef/A_Moment%27s_Rest_T.png/revision/latest/scale-to-width-down/800?cb=20210922234626",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1a/Summer_Night_Festival.png/revision/latest/scale-to-width-down/800?cb=20210720191021",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9f/Taking_A_Lost_Hand_T.png/revision/latest/scale-to-width-down/800?cb=20210621063900",
            "https://static.wikia.nocookie.net/projectsekai/images/3/33/Between_Feelings_And_Reality_T.png/revision/latest/scale-to-width-down/800?cb=20210510060043",
            "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Feelings_That_I%27ve_Realized_T.png/revision/latest/scale-to-width-down/800?cb=20210411060020",
            "https://static.wikia.nocookie.net/projectsekai/images/c/cf/Trust_You.png/revision/latest/scale-to-width-down/800?cb=20210218044113",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a0/Rooftop_Friendship_T.png/revision/latest/scale-to-width-down/800?cb=20201210063829",
            "https://static.wikia.nocookie.net/projectsekai/images/9/9d/A_Moment_Of_Jest_T.png/revision/latest/scale-to-width-down/800?cb=20240810180823",
            "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Unyielding_Obsession_T.png/revision/latest/scale-to-width-down/800?cb=20220522162504",
            "https://static.wikia.nocookie.net/projectsekai/images/6/6d/25-ji%2C_Nightcord_de._%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20220522153725",
            "https://static.wikia.nocookie.net/projectsekai/images/1/1c/Obsessed_With_Cuteness.png/revision/latest/scale-to-width-down/800?cb=20230807082639",
        ];
        const MIZUKI_CAPTIONS: &[&str] = &[
            "🎂 Happy Birthday!! 2026",
            "🎂 Happy Birthday!! 2025",
            "🎂 Happy Birthday!! 2024",
            "🎂 Happy Birthday!! 2023",
            "🎂 Happy Birthday!!",
            "⭐⭐ Balancing Studies And Fun",
            "⭐⭐⭐⭐ Overlapping Thoughts From The Past",
            "⭐⭐ No Matter Where, If We're Together",
            "⭐⭐⭐⭐ A Little Time With A Little You",
            "⭐⭐⭐⭐ Struggles Of Making My Own Clothes",
            "⭐⭐⭐⭐ Fun Time Probing At One's Mind",
            "⭐⭐⭐ Sensing The Turbulence",
            "⭐⭐⭐⭐ Big Smile Live On Camera!",
            "⭐⭐ Featuring Lovelitchi",
            "⭐⭐⭐⭐ Designing My Own Tomorrow",
            "⭐⭐⭐⭐ Cuteness For You",
            "⭐⭐⭐ To Be There With You",
            "⭐⭐ A Party With Everyone",
            "⭐⭐⭐⭐ Peace And Donuts!",
            "⭐⭐⭐ Embroidery Enjoyment",
            "⭐⭐ Let's Enjoy The Movie!",
            "⭐⭐⭐⭐ Cascading Feelings",
            "⭐⭐⭐⭐ It's All Over",
            "⭐⭐ For A Jolly Test Of Courage!",
            "⭐⭐⭐⭐ Wanted To Say It In Person",
            "⭐⭐ The Flavor You Deserve",
            "⭐⭐⭐⭐ Encouraged By Kindness",
            "⭐⭐ Featuring BONBONRIBBON",
            "⭐⭐⭐⭐ You Gotta Come With Me!",
            "⭐⭐ Brand New Style",
            "⭐⭐⭐⭐ A Detour With You",
            "⭐⭐⭐⭐ Perfect Presentation!",
            "⭐⭐⭐ An Awaited Notification",
            "⭐⭐ Putting A Name To The Face",
            "⭐⭐⭐⭐ What I've Learned",
            "⭐⭐⭐⭐ Retail Therapy",
            "⭐⭐⭐⭐ Solitude Utopia",
            "⭐⭐⭐ I'll Go Ask Li'l Bro Too!",
            "⭐⭐⭐⭐ What Gave Me Courage",
            "⭐⭐⭐⭐ Don't Be Scared",
            "⭐⭐⭐⭐ Smell You Later!",
            "⭐⭐ A Night With Just The Three Of Us",
            "⭐⭐⭐⭐ Making Chocolates With Children",
            "⭐⭐⭐⭐ After Parties That Became A Regular Thing",
            "⭐⭐⭐⭐ Reverse Hermit",
            "⭐⭐⭐⭐ A Moment's Rest",
            "⭐⭐ Summer Night Festival",
            "⭐⭐⭐ Taking A Lost Hand",
            "⭐⭐⭐⭐ Between Feelings And Reality",
            "⭐⭐⭐⭐ Feelings That I've Realized",
            "⭐⭐ Trust You",
            "⭐⭐⭐⭐ Rooftop Friendship",
            "⭐⭐⭐ A Moment Of Jest",
            "⭐⭐⭐ Unyielding Obsession",
            "⭐⭐ 25-ji, Nightcord de.",
            "⭐ Obsessed With Cuteness",
        ];

        pub const CHARACTERS: &[Character] = &[
            Character {
                key: "miku",
                name: "🎤 Hatsune Miku",
                unit: "Virtual Singer",
                birthday: "31/08",
                quote: "Hãy cùng tạo nên âm nhạc nhé!",
                color: 0x39C5BB,
                info: "Ca sĩ ảo nổi tiếng nhất thế giới.\nXuất hiện trong nhiều SEKAI khác nhau.",
                images: MIKU_IMAGES,
                captions: MIKU_CAPTIONS,
            },
            Character {
                key: "luka",
                name: "💗 Megurine Luka",
                unit: "Virtual Singer",
                birthday: "30/01",
                quote: "Âm nhạc luôn kết nối mọi người.",
                color: 0xF6A4C9,
                info: "Virtual Singer trưởng thành và dịu dàng.",
                images: LUKA_IMAGES,
                captions: LUKA_CAPTIONS,
            },
            Character {
                key: "meiko",
                name: "🍷 MEIKO",
                unit: "Virtual Singer",
                birthday: "05/11",
                quote: "Hãy tự tin tiến về phía trước.",
                color: 0xD84B4B,
                info: "Virtual Singer đáng tin cậy.",
                images: MEIKO_IMAGES,
                captions: MEIKO_CAPTIONS,
            },
            Character {
                key: "rin",
                name: "🍊 Kagamine Rin",
                unit: "Virtual Singer",
                birthday: "27/12",
                quote: "Cùng vui vẻ nào!",
                color: 0xFFD54F,
                info: "Một nửa của bộ đôi Kagamine.",
                images: RIN_IMAGES,
                captions: RIN_CAPTIONS,
            },
            Character {
                key: "len",
                name: "🍌 Kagamine Len",
                unit: "Virtual Singer",
                birthday: "27/12",
                quote: "Mình sẽ cố gắng hết sức!",
                color: 0xF9E64F,
                info: "Một nửa của bộ đôi Kagamine.",
                images: LEN_IMAGES,
                captions: LEN_CAPTIONS,
            },
            Character {
                key: "kaito",
                name: "🧣 KAITO",
                unit: "Virtual Singer",
                birthday: "17/02",
                quote: "Đừng lo, mọi chuyện sẽ ổn thôi.",
                color: 0x4F7FFF,
                info: "Virtual Singer đáng tin cậy.",
                images: KAITO_IMAGES,
                captions: KAITO_CAPTIONS,
            },
            Character {
                key: "ichika",
                name: "🎸 Ichika Hoshino",
                unit: "Leo/need",
                birthday: "11/08",
                quote: "Mình muốn truyền tải cảm xúc qua âm nhạc.",
                color: 0x33A1FF,
                info: "Guitarist và vocalist của Leo/need.",
                images: ICHIKA_IMAGES,
                captions: ICHIKA_CAPTIONS,
            },
            Character {
                key: "saki",
                name: "⭐ Saki Tenma",
                unit: "Leo/need",
                birthday: "09/05",
                quote: "Mỗi ngày đều thật tuyệt vời!",
                color: 0xFFE066,
                info: "Keyboardist của Leo/need.\nEm gái của Tsukasa Tenma.",
                images: SAKI_IMAGES,
                captions: SAKI_CAPTIONS,
            },
            Character {
                key: "honami",
                name: "🥁 Honami Mochizuki",
                unit: "Leo/need",
                birthday: "27/10",
                quote: "Mình muốn giúp đỡ mọi người.",
                color: 0xF4B183,
                info: "Drummer của Leo/need.",
                images: HONAMI_IMAGES,
                captions: HONAMI_CAPTIONS,
            },
            Character {
                key: "shiho",
                name: "🎸 Shiho Hinomori",
                unit: "Leo/need",
                birthday: "08/01",
                quote: "Âm nhạc là thứ mình yêu thích nhất.",
                color: 0x8BC34A,
                info: "Bassist của Leo/need.",
                images: SHIHO_IMAGES,
                captions: SHIHO_CAPTIONS,
            },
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
                images: HARUKA_IMAGES,
                captions: HARUKA_CAPTIONS,
            },
            Character {
                key: "airi",
                name: "🍑 Airi Momoi",
                unit: "MORE MORE JUMP!",
                birthday: "19/03",
                quote: "Đừng đánh giá thấp thần tượng nhé!",
                color: 0xFF9EAA,
                info: "Học sinh năm ba tại Miyamasuzaka Girls Academy.\nThành viên MORE MORE JUMP!.\nLuôn năng động và mang lại bầu không khí vui vẻ.",
                images: AIRI_IMAGES,
                captions: AIRI_CAPTIONS,
            },
            Character {
                key: "shizuku",
                name: "💧 Shizuku Hinomori",
                unit: "MORE MORE JUMP!",
                birthday: "06/12",
                quote: "Mình muốn giúp đỡ mọi người.",
                color: 0x7CD4FF,
                info: "Học sinh năm ba tại Miyamasuzaka Girls Academy.\nThành viên MORE MORE JUMP!.\nNgười chị dịu dàng và luôn quan tâm đến mọi người.",
                images: SHIZUKU_IMAGES,
                captions: SHIZUKU_CAPTIONS,
            },
            Character {
                key: "kohane",
                name: "🐹 Kohane Azusawa",
                unit: "Vivid BAD SQUAD",
                birthday: "02/03",
                quote: "Mình muốn hát cùng mọi người.",
                color: 0xFFB74D,
                info: "Thành viên Vivid BAD SQUAD.\nMột cô gái nhút nhát nhưng rất yêu âm nhạc.",
                images: KOHANE_IMAGES,
                captions: KOHANE_CAPTIONS,
            },
            Character {
                key: "an",
                name: "🎧 An Shiraishi",
                unit: "Vivid BAD SQUAD",
                birthday: "26/07",
                quote: "Hãy cho cả thế giới thấy âm nhạc của chúng ta!",
                color: 0x4FC3F7,
                info: "Thành viên Vivid BAD SQUAD.\nCon gái của chủ quán cà phê WEEKEND GARAGE.",
                images: AN_IMAGES,
                captions: AN_CAPTIONS,
            },
            Character {
                key: "akito",
                name: "🍊 Akito Shinonome",
                unit: "Vivid BAD SQUAD",
                birthday: "12/11",
                quote: "Tôi sẽ vượt qua bất kỳ giới hạn nào.",
                color: 0xFF8A65,
                info: "Thành viên Vivid BAD SQUAD.\nEm trai của Ena Shinonome.",
                images: AKITO_IMAGES,
                captions: AKITO_CAPTIONS,
            },
            Character {
                key: "toya",
                name: "☕ Toya Aoyagi",
                unit: "Vivid BAD SQUAD",
                birthday: "25/05",
                quote: "Tôi muốn tự chọn con đường của mình.",
                color: 0x64B5F6,
                info: "Thành viên Vivid BAD SQUAD.\nTừng được đào tạo piano cổ điển.",
                images: TOYA_IMAGES,
                captions: TOYA_CAPTIONS,
            },
            Character {
                key: "tsukasa",
                name: "🌟 Tsukasa Tenma",
                unit: "Wonderlands x Showtime",
                birthday: "17/05",
                quote: "Ta sẽ trở thành ngôi sao sáng nhất!",
                color: 0xFFD54F,
                info: "Trưởng nhóm Wonderlands x Showtime.\nAnh trai của Saki Tenma.",
                images: TSUKASA_IMAGES,
                captions: TSUKASA_CAPTIONS,
            },
            Character {
                key: "emu",
                name: "🍬 Emu Otori",
                unit: "Wonderlands x Showtime",
                birthday: "09/09",
                quote: "Wonderhoy~!",
                color: 0xFF80AB,
                info: "Thành viên Wonderlands x Showtime.\nLuôn tràn đầy năng lượng và niềm vui.",
                images: EMU_IMAGES,
                captions: EMU_CAPTIONS,
            },
            Character {
                key: "nene",
                name: "🎮 Nene Kusanagi",
                unit: "Wonderlands x Showtime",
                birthday: "20/07",
                quote: "Mình sẽ cố gắng hết sức.",
                color: 0x81C784,
                info: "Thành viên Wonderlands x Showtime.\nYêu thích game và hát rất hay.",
                images: NENE_IMAGES,
                captions: NENE_CAPTIONS,
            },
            Character {
                key: "rui",
                name: "🎈 Rui Kamishiro",
                unit: "Wonderlands x Showtime",
                birthday: "24/06",
                quote: "Ý tưởng thú vị vừa xuất hiện rồi.",
                color: 0xBA68C8,
                info: "Đạo diễn sân khấu của Wonderlands x Showtime.\nThiên tài sáng tạo.",
                images: RUI_IMAGES,
                captions: RUI_CAPTIONS,
            },
            Character {
                key: "kanade",
                name: "🎼 Kanade Yoisaki",
                unit: "Nightcord at 25:00",
                birthday: "10/02",
                quote: "Mình muốn cứu ai đó bằng âm nhạc.",
                color: 0xB39DDB,
                info: "Người sáng tác nhạc của Nightcord at 25:00.",
                images: KANADE_IMAGES,
                captions: KANADE_CAPTIONS,
            },
            Character {
                key: "mafuyu",
                name: "❄️ Mafuyu Asahina",
                unit: "Nightcord at 25:00",
                birthday: "27/01",
                quote: "Mình thật sự là ai...?",
                color: 0x90CAF9,
                info: "Thành viên Nightcord at 25:00.\nMột học sinh ưu tú với nhiều áp lực.",
                images: MAFUYU_IMAGES,
                captions: MAFUYU_CAPTIONS,
            },
            Character {
                key: "ena",
                name: "🎨 Ena Shinonome",
                unit: "Nightcord at 25:00",
                birthday: "30/04",
                quote: "Tôi muốn mọi người công nhận mình.",
                color: 0xF48FB1,
                info: "Thành viên Nightcord at 25:00.\nChị gái của Akito Shinonome.",
                images: ENA_IMAGES,
                captions: ENA_CAPTIONS,
            },
            Character {
                key: "mizuki",
                name: "🎀 Mizuki Akiyama",
                unit: "Nightcord at 25:00",
                birthday: "27/08",
                quote: "Hãy sống đúng với bản thân nhé.",
                color: 0xCE93D8,
                info: "Thành viên Nightcord at 25:00.\nChuyên thiết kế trang phục và phụ kiện.",
                images: MIZUKI_IMAGES,
                captions: MIZUKI_CAPTIONS,
            },
        ];

        pub fn find_character(key: &str) -> Option<&'static Character> {
            let lower = key.to_lowercase();
            CHARACTERS.iter().find(|c| c.key == lower)
        }
    }

    pub mod cards {
        use rand::seq::SliceRandom;
        use rand::Rng;

        #[derive(Debug, Clone, Copy)]
        pub struct Card {
            pub id: &'static str,
            pub name: &'static str,
            pub character: &'static str,
            pub rarity: u8,
            pub image: &'static str,
        }

        pub fn rarity_label(rarity: u8) -> &'static str {
            match rarity {
                1 => "⭐ 1★",
                2 => "⭐⭐ 2★",
                3 => "⭐⭐⭐ 3★",
                4 => "⭐⭐⭐⭐ 4★",
                5 => "🎂 Birthday/Anniv",
                _ => "⭐",
            }
        }

        pub const CARDS: &[Card] = &[
            Card { id: "ichika_1", name: "Distant Yet Caring", character: "Ichika Hoshino", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1d/Distant_Yet_Caring.png/revision/latest/scale-to-width-down/800?cb=20260507054752" },
            Card { id: "ichika_2", name: "Leo/need", character: "Ichika Hoshino", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b9/Leo_need_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20220522151246" },
            Card { id: "ichika_3", name: "Beyond The Sky", character: "Ichika Hoshino", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Beyond_The_Sky_T.png/revision/latest/scale-to-width-down/800?cb=20220522154358" },
            Card { id: "ichika_4", name: "Words Before Dawn", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/70/Words_Before_Dawn_T.png/revision/latest/scale-to-width-down/800?cb=20220522145332" },
            Card { id: "saki_5", name: "The Ever Cheerful One", character: "Saki Tenma", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e2/The_Ever_Cheerful_One.png/revision/latest/scale-to-width-down/800?cb=20250910210043" },
            Card { id: "saki_6", name: "Leo/need", character: "Saki Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/53/Leo_need_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20220522151527" },
            Card { id: "saki_7", name: "100 Things I Want To Do", character: "Saki Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/51/100_Things_I_Want_To_Do_T.png/revision/latest/scale-to-width-down/800?cb=20220522154545" },
            Card { id: "honami_9", name: "The Kind Honor Student", character: "Honami Mochizuki", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/0/06/The_Kind_Honor_Student.png/revision/latest/scale-to-width-down/800?cb=20250910210122" },
            Card { id: "honami_10", name: "Leo/need", character: "Honami Mochizuki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a2/Leo_need_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20201109053609" },
            Card { id: "honami_11", name: "Unchanging Flavor", character: "Honami Mochizuki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7d/Unchanging_Flavor_T.png/revision/latest/scale-to-width-down/800?cb=20220522155116" },
            Card { id: "shiho_13", name: "Distant Loner", character: "Shiho Hinomori", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f9/Distant_Loner.png/revision/latest/scale-to-width-down/800?cb=20250911070957" },
            Card { id: "shiho_14", name: "Leo/need", character: "Shiho Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e4/Leo_need_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20220522151627" },
            Card { id: "shiho_15", name: "Lingering Melody", character: "Shiho Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1e/Lingering_Melody_T.png/revision/latest/scale-to-width-down/800?cb=20220522155229" },
            Card { id: "minori_17", name: "Aiming To Be An Idol!", character: "Minori Hanasato", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/3/38/Aiming_To_Be_An_Idol%21.png/revision/latest/scale-to-width-down/800?cb=20230807084403" },
            Card { id: "minori_18", name: "MORE MORE JUMP!", character: "Minori Hanasato", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a7/MORE_MORE_JUMP%21_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20220522151825" },
            Card { id: "minori_19", name: "Pre-Show Prep", character: "Minori Hanasato", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bd/Pre-Show_Prep_T.png/revision/latest/scale-to-width-down/800?cb=20220522155441" },
            Card { id: "haruka_21", name: "Former National Idol", character: "Haruka Kiritani", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cd/Former_National_Idol.png/revision/latest/scale-to-width-down/800?cb=20230807095644" },
            Card { id: "haruka_22", name: "MORE MORE JUMP!", character: "Haruka Kiritani", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2c/MORE_MORE_JUMP%21_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20201108165942" },
            Card { id: "haruka_23", name: "The Non-Idol Me", character: "Haruka Kiritani", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a1/The_Non-Idol_Me_T.png/revision/latest/scale-to-width-down/800?cb=20220522155711" },
            Card { id: "airi_25", name: "Unyielding Idol Spirit", character: "Airi Momoi", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/0/08/Unyielding_Idol_Spirit.png/revision/latest/scale-to-width-down/800?cb=20230807095833" },
            Card { id: "airi_26", name: "MORE MORE JUMP!", character: "Airi Momoi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1f/MORE_MORE_JUMP%21_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20251221103210" },
            Card { id: "airi_27", name: "Follow Your Dreams!", character: "Airi Momoi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/2/25/Follow_Your_Dreams%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221103318" },
            Card { id: "shizuku_29", name: "Beautiful Active Idol", character: "Shizuku Hinomori", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/5/51/Beautiful_Active_Idol.png/revision/latest/scale-to-width-down/800?cb=20230807091833" },
            Card { id: "shizuku_30", name: "MORE MORE JUMP!", character: "Shizuku Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/35/MORE_MORE_JUMP%21_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20220522152721" },
            Card { id: "shizuku_31", name: "On A Flashy Stage", character: "Shizuku Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/05/On_A_Flashy_Stage_T.png/revision/latest/scale-to-width-down/800?cb=20220522155914" },
            Card { id: "kohane_33", name: "Tiny Timid Creature", character: "Kohane Azusawa", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/1/11/Tiny_Timid_Creature.png/revision/latest/scale-to-width-down/800?cb=20230807082229" },
            Card { id: "kohane_34", name: "Vivid BAD SQUAD", character: "Kohane Azusawa", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f6/Vivid_BAD_SQUAD_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20220522152750" },
            Card { id: "kohane_35", name: "A Quick Breather", character: "Kohane Azusawa", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fd/A_Quick_Breather_T.png/revision/latest/scale-to-width-down/800?cb=20240127050653" },
            Card { id: "an_37", name: "Charismatic Singer", character: "An Shiraishi", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ed/Charismatic_Singer.png/revision/latest/scale-to-width-down/800?cb=20230807095943" },
            Card { id: "an_38", name: "Vivid BAD SQUAD", character: "An Shiraishi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8e/Vivid_BAD_SQUAD_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20220522152816" },
            Card { id: "an_39", name: "Top-Notch Server!", character: "An Shiraishi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/3/35/Top-Notch_Server%21_T.png/revision/latest/scale-to-width-down/800?cb=20220522160215" },
            Card { id: "akito_41", name: "Well-Known Big Shot", character: "Akito Shinonome", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/1/19/Well-Known_Big_Shot.png/revision/latest/scale-to-width-down/800?cb=20230807074949" },
            Card { id: "akito_42", name: "Vivid BAD SQUAD", character: "Akito Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/01/Vivid_BAD_SQUAD_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20220522152905" },
            Card { id: "akito_43", name: "Bristling Irritation", character: "Akito Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c7/Bristling_Irritation_T.png/revision/latest/scale-to-width-down/800?cb=20220522160331" },
            Card { id: "toya_45", name: "Classical Prodigy", character: "Toya Aoyagi", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/4/40/Classical_Prodigy.png/revision/latest/scale-to-width-down/800?cb=20230807083146" },
            Card { id: "toya_46", name: "Vivid BAD SQUAD", character: "Toya Aoyagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/aa/Vivid_BAD_SQUAD_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20220522152928" },
            Card { id: "toya_47", name: "Broken Bonds", character: "Toya Aoyagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/8/87/Broken_Bonds_T.png/revision/latest/scale-to-width-down/800?cb=20220522160710" },
            Card { id: "tsukasa_49", name: "Headed For Stardom!", character: "Tsukasa Tenma", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/0/03/Headed_For_Stardom%21.png/revision/latest/scale-to-width-down/800?cb=20230807100033" },
            Card { id: "tsukasa_50", name: "Wonderlands x Showtime", character: "Tsukasa Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/32/Wonderlands_x_Showtime_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20220522153138" },
            Card { id: "tsukasa_51", name: "Mascot Greeting", character: "Tsukasa Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b0/Mascot_Greeting_T.png/revision/latest/scale-to-width-down/800?cb=20220522161248" },
            Card { id: "emu_53", name: "Hyper★Positive", character: "Emu Otori", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/1/16/Hyper%E2%98%85Positive.png/revision/latest/scale-to-width-down/800?cb=20230807080815" },
            Card { id: "emu_54", name: "Wonderlands x Showtime", character: "Emu Otori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/88/Wonderlands_x_Showtime_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20220522153215" },
            Card { id: "emu_55", name: "Time For A Strategy Meeting!", character: "Emu Otori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8b/Time_For_A_Strategy_Meeting%21_T.png/revision/latest/scale-to-width-down/800?cb=20220522161434" },
            Card { id: "nene_57", name: "Sharp-Tongued And Unsociable", character: "Nene Kusanagi", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f8/Sharp-Tongued_And_Unsociable.png/revision/latest/scale-to-width-down/800?cb=20250910205925" },
            Card { id: "nene_58", name: "Wonderlands x Showtime", character: "Nene Kusanagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/18/Wonderlands_x_Showtime_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20220522153235" },
            Card { id: "nene_59", name: "Backstage Operator", character: "Nene Kusanagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3f/Backstage_Operator_T.png/revision/latest/scale-to-width-down/800?cb=20220522161525" },
            Card { id: "rui_61", name: "Carefree Prodigy", character: "Rui Kamishiro", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Carefree_Prodigy.png/revision/latest/scale-to-width-down/800?cb=20230807095604" },
            Card { id: "rui_62", name: "Wonderlands x Showtime", character: "Rui Kamishiro", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7f/Wonderlands_x_Showtime_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20220522153255" },
            Card { id: "rui_63", name: "Evasive Entertainer", character: "Rui Kamishiro", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fb/Evasive_Entertainer_T.png/revision/latest/scale-to-width-down/800?cb=20220522161609" },
            Card { id: "kanade_65", name: "Loved By Music", character: "Kanade Yoisaki", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/7/77/Loved_By_Music.png/revision/latest/scale-to-width-down/800?cb=20230807100059" },
            Card { id: "kanade_66", name: "25-ji, Nightcord de.", character: "Kanade Yoisaki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9c/25-ji%2C_Nightcord_de._%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20250910205419" },
            Card { id: "kanade_67", name: "Beyond The Screen...", character: "Kanade Yoisaki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f4/Beyond_The_Screen..._T.png/revision/latest/scale-to-width-down/800?cb=20220522162122" },
            Card { id: "mafuyu_69", name: "The Honor Student", character: "Mafuyu Asahina", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5b/The_Honor_Student.png/revision/latest/scale-to-width-down/800?cb=20230807083920" },
            Card { id: "mafuyu_70", name: "25-ji, Nightcord de.", character: "Mafuyu Asahina", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/13/25-ji%2C_Nightcord_de._%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20220522153348" },
            Card { id: "mafuyu_71", name: "The \"Good\" Me", character: "Mafuyu Asahina", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d7/The_%22Good%22_Me_T.png/revision/latest/scale-to-width-down/800?cb=20220522162247" },
            Card { id: "ena_73", name: "Social Media Obsessed Artist", character: "Ena Shinonome", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/e/eb/Social_Media_Obsessed_Artist.png/revision/latest/scale-to-width-down/800?cb=20230807095932" },
            Card { id: "ena_74", name: "25-ji, Nightcord de.", character: "Ena Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cf/25-ji%2C_Nightcord_de._%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20220522153437" },
            Card { id: "ena_75", name: "The Best Angle", character: "Ena Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/52/The_Best_Angle_T.png/revision/latest/scale-to-width-down/800?cb=20220522162419" },
            Card { id: "mizuki_77", name: "Obsessed With Cuteness", character: "Mizuki Akiyama", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1c/Obsessed_With_Cuteness.png/revision/latest/scale-to-width-down/800?cb=20230807082639" },
            Card { id: "mizuki_78", name: "25-ji, Nightcord de.", character: "Mizuki Akiyama", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6d/25-ji%2C_Nightcord_de._%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20220522153725" },
            Card { id: "mizuki_79", name: "Unyielding Obsession", character: "Mizuki Akiyama", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Unyielding_Obsession_T.png/revision/latest/scale-to-width-down/800?cb=20220522162504" },
            Card { id: "miku_81", name: "Legendary Songstress", character: "Hatsune Miku", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4f/Legendary_Songstress.png/revision/latest/scale-to-width-down/800?cb=20231021140242" },
            Card { id: "miku_82", name: "School SEKAI", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/96/School_SEKAI_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20220522153739" },
            Card { id: "miku_83", name: "Stage SEKAI", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0b/Stage_SEKAI_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20220522153823" },
            Card { id: "miku_84", name: "Street SEKAI", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d9/Street_SEKAI_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20220522153841" },
            Card { id: "miku_85", name: "Wonderland SEKAI", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3e/Wonderland_SEKAI_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20220522153927" },
            Card { id: "miku_86", name: "Empty SEKAI", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/32/Empty_SEKAI_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20220522153941" },
            Card { id: "miku_87", name: "Protective Gaze", character: "Hatsune Miku", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/01/Protective_Gaze_T.png/revision/latest/scale-to-width-down/800?cb=20220522162859" },
            Card { id: "miku_88", name: "The Big Debut", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d3/The_Big_Debut_T.png/revision/latest/scale-to-width-down/800?cb=20220522150024" },
            Card { id: "rin_89", name: "Bursting With Energy!", character: "Kagamine Rin", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6e/Bursting_With_Energy%21.png/revision/latest/scale-to-width-down/800?cb=20230807092154" },
            Card { id: "rin_90", name: "Stage SEKAI", character: "Kagamine Rin", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/2/21/Stage_SEKAI_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20220522153955" },
            Card { id: "rin_91", name: "Sparkling Performance", character: "Kagamine Rin", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/9/98/Sparkling_Performance_T.png/revision/latest/scale-to-width-down/800?cb=20220522162944" },
            Card { id: "rin_92", name: "Heated Argument", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/38/Heated_Argument_T.png/revision/latest/scale-to-width-down/800?cb=20220522150356" },
            Card { id: "len_93", name: "Bursting With Power!", character: "Kagamine Len", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/3/35/Bursting_With_Power%21.png/revision/latest/scale-to-width-down/800?cb=20230807092130" },
            Card { id: "len_94", name: "Street SEKAI", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b8/Street_SEKAI_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20220522154059" },
            Card { id: "len_95", name: "Reluctant Reconciliation", character: "Kagamine Len", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/13/Reluctant_Reconciliation_T.png/revision/latest/scale-to-width-down/800?cb=20220522163032" },
            Card { id: "len_96", name: "New Troupe Member!", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/dc/New_Troupe_Member%21_T.png/revision/latest/scale-to-width-down/800?cb=20220522150650" },
            Card { id: "luka_97", name: "Cool Beauty", character: "Megurine Luka", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Cool_Beauty.png/revision/latest/scale-to-width-down/800?cb=20230807095736" },
            Card { id: "luka_98", name: "School SEKAI", character: "Megurine Luka", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f4/School_SEKAI_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20220522154115" },
            Card { id: "luka_99", name: "Guiding Hand", character: "Megurine Luka", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/8/85/Guiding_Hand_T.png/revision/latest/scale-to-width-down/800?cb=20220522163124" },
            Card { id: "meiko_101", name: "Red Melody", character: "MEIKO", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/a/aa/Red_Melody.png/revision/latest/scale-to-width-down/800?cb=20230807095747" },
            Card { id: "meiko_102", name: "Street SEKAI", character: "MEIKO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/2/24/Street_SEKAI_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20220522154216" },
            Card { id: "meiko_103", name: "A Quality Blend", character: "MEIKO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5d/A_Quality_Blend_T.png/revision/latest/scale-to-width-down/800?cb=20220522163401" },
            Card { id: "kaito_105", name: "Cool Blue Melody", character: "KAITO", rarity: 1, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6b/Cool_Blue_Melody.png/revision/latest/scale-to-width-down/800?cb=20230807095539" },
            Card { id: "kaito_106", name: "Wonderland SEKAI", character: "KAITO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fc/Wonderland_SEKAI_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20220522154231" },
            Card { id: "kaito_107", name: "Troupe Positions Open!", character: "KAITO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2b/Troupe_Positions_Open%21_T.png/revision/latest/scale-to-width-down/800?cb=20220522165035" },
            Card { id: "saki_109", name: "Rainy Distance", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/35/Rainy_Distance_T.png/revision/latest/scale-to-width-down/800?cb=20201117165041" },
            Card { id: "luka_110", name: "Wiping Away Twilight Rain", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bf/Wiping_Away_Twilight_Rain_T.png/revision/latest/scale-to-width-down/800?cb=20201117165311" },
            Card { id: "shiho_111", name: "Recognizable Passion", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bc/Recognizable_Passion_T.png/revision/latest/scale-to-width-down/800?cb=20201028121510" },
            Card { id: "honami_112", name: "Rest Well", character: "Honami Mochizuki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/52/Rest_Well_T.png/revision/latest/scale-to-width-down/800?cb=20201112214602" },
            Card { id: "ichika_113", name: "Starry Steps", character: "Ichika Hoshino", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/97/Starry_Steps.png/revision/latest/scale-to-width-down/800?cb=20250910205118" },
            Card { id: "mafuyu_114", name: "Captive Masquerade", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e2/Captive_Masquerade_T.png/revision/latest/scale-to-width-down/800?cb=20201104115941" },
            Card { id: "kanade_115", name: "Lifelike", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ed/Lifelike_T.png/revision/latest/scale-to-width-down/800?cb=20201029102916" },
            Card { id: "miku_116", name: "Severed Thread", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ac/Severed_Thread_T.png/revision/latest/scale-to-width-down/800?cb=20201028111232" },
            Card { id: "mizuki_117", name: "A Moment Of Jest", character: "Mizuki Akiyama", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9d/A_Moment_Of_Jest_T.png/revision/latest/scale-to-width-down/800?cb=20240810180823" },
            Card { id: "ena_118", name: "Marionette Dress", character: "Ena Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/92/Marionette_Dress.png/revision/latest/scale-to-width-down/800?cb=20201104120624" },
            Card { id: "rui_119", name: "Unexpected Happenings", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Unexpected_Happenings_T.png/revision/latest/scale-to-width-down/800?cb=20201103154414" },
            Card { id: "minori_120", name: "Wh-Wh-Wh-What?!", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/38/Wh-Wh-Wh-What%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20201118110315" },
            Card { id: "tsukasa_120", name: "Zombies?! Time To Panic!", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/43/Zombies%3F%21_Time_To_Panic%21_T.png/revision/latest/scale-to-width-down/800?cb=20201104121445" },
            Card { id: "kaito_121", name: "A Chat With The Lost", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/dd/A_Chat_With_The_Lost_T.png/revision/latest/scale-to-width-down/800?cb=20240810180348" },
            Card { id: "emu_122", name: "Panda Rider", character: "Emu Otori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e7/Panda_Rider_T.png/revision/latest/scale-to-width-down/800?cb=20201104121539" },
            Card { id: "nene_123", name: "Wonder Wand", character: "Nene Kusanagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b9/Wonder_Wand.png/revision/latest/scale-to-width-down/800?cb=20201106094320" },
            Card { id: "emu_124", name: "Sprint! Relay Anchor☆", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f1/Sprint%21_Relay_Anchor%E2%98%86_T.png/revision/latest/scale-to-width-down/800?cb=20201109065051" },
            Card { id: "haruka_125", name: "Blessings Abound", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/96/Blessings_Abound_T.png/revision/latest/scale-to-width-down/800?cb=20240810181451" },
            Card { id: "miku_126", name: "Time To Cheer!", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/88/Time_To_Cheer%21_T.png/revision/latest/scale-to-width-down/800?cb=20201109065043" },
            Card { id: "mafuyu_127", name: "Super Exciting Three-Legged Race?", character: "Mafuyu Asahina", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a0/Super_Exciting_Three-Legged_Race%3F_T.png/revision/latest/scale-to-width-down/800?cb=20201110072041" },
            Card { id: "saki_128", name: "Sports Festival Committee!", character: "Saki Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/39/Sports_Festival_Committee%21.png/revision/latest/scale-to-width-down/800?cb=20201109065040" },
            Card { id: "airi_129", name: "Always Looking Ahead", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3b/Always_Looking_Ahead_T.png/revision/latest/scale-to-width-down/800?cb=20251221103434" },
            Card { id: "mafuyu_131", name: "All I Can Do Is Watch Over", character: "Mafuyu Asahina", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7c/All_I_Can_Do_Is_Watch_Over.png/revision/latest/scale-to-width-down/800?cb=20260111060156" },
            Card { id: "rin_131", name: "All To See You Smile", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bf/All_To_See_You_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20201118104324" },
            Card { id: "shizuku_132", name: "What I Want To Become", character: "Shizuku Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c3/What_I_Want_To_Become_T.png/revision/latest/scale-to-width-down/800?cb=20201118103533" },
            Card { id: "haruka_133", name: "Bubbly Blue", character: "Haruka Kiritani", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c7/Bubbly_Blue.png/revision/latest/scale-to-width-down/800?cb=20201118125714" },
            Card { id: "an_134", name: "Despite Being Partners", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9d/Despite_Being_Partners_T.png/revision/latest/scale-to-width-down/800?cb=20201130060034" },
            Card { id: "kohane_135", name: "Once More, Together", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2f/Once_More%2C_Together_T.png/revision/latest/scale-to-width-down/800?cb=20201130053127" },
            Card { id: "akito_136", name: "Because We're Partners", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/50/Because_We%27re_Partners_T.png/revision/latest/scale-to-width-down/800?cb=20201130052935" },
            Card { id: "toya_137", name: "Relaxing Cafe Break", character: "Toya Aoyagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/67/Relaxing_Cafe_Break_T.png/revision/latest/scale-to-width-down/800?cb=20201130051049" },
            Card { id: "meiko_138", name: "Warm Gaze", character: "MEIKO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b0/Warm_Gaze.png/revision/latest/scale-to-width-down/800?cb=20201130055809" },
            Card { id: "mizuki_139", name: "Rooftop Friendship", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a0/Rooftop_Friendship_T.png/revision/latest/scale-to-width-down/800?cb=20201210063829" },
            Card { id: "kaito_140", name: "Secret Guidance", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/aa/Secret_Guidance_T.png/revision/latest/scale-to-width-down/800?cb=20201210063834" },
            Card { id: "tsukasa_141", name: "I'm The Lead!", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4b/I%27m_The_Lead%21_T.png/revision/latest/scale-to-width-down/800?cb=20201210063832" },
            Card { id: "nene_142", name: "Animal Cotton Candy♪", character: "Nene Kusanagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7e/Animal_Cotton_Candy%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20201210063824" },
            Card { id: "toya_143", name: "Unexpected Talent?", character: "Toya Aoyagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/76/Unexpected_Talent%3F.png/revision/latest/scale-to-width-down/800?cb=20201211130953" },
            Card { id: "nene_144", name: "Gift From Above", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ab/Gift_From_Above_T.png/revision/latest/scale-to-width-down/800?cb=20201218100804" },
            Card { id: "miku_145", name: "Wonder☆Christmas!", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ec/Wonder%E2%98%86Christmas%21_T.png/revision/latest/scale-to-width-down/800?cb=20201218101332" },
            Card { id: "meiko_146", name: "Tell Me About Your Christmas♪", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0d/Tell_Me_About_Your_Christmas%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20201218101125" },
            Card { id: "rui_147", name: "Sound Sleep", character: "Rui Kamishiro", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4e/Sound_Sleep_T.png/revision/latest/scale-to-width-down/800?cb=20201218100656" },
            Card { id: "emu_148", name: "Reindeer Headband☆", character: "Emu Otori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5d/Reindeer_Headband%E2%98%86.png/revision/latest/scale-to-width-down/800?cb=20201220074146" },
            Card { id: "miku_149", name: "Powerful Smile", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1c/Powerful_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20220714202344" },
            Card { id: "len_150", name: "Absolute Strongest Duo?!", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/51/Absolute_Strongest_Duo%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20221124015052" },
            Card { id: "luka_151", name: "Elegant Smile", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/85/Elegant_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20220714202636" },
            Card { id: "ena_152", name: "New Year's At The Shinonomes", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b5/New_Year%27s_At_The_Shinonomes_T.png/revision/latest/scale-to-width-down/800?cb=20221124015335" },
            Card { id: "saki_153", name: "Most Important Wish", character: "Saki Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/02/Most_Important_Wish_T.png/revision/latest/scale-to-width-down/800?cb=20201230090740" },
            Card { id: "tsukasa_154", name: "New Year's With All", character: "Tsukasa Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/63/New_Year%27s_With_All.png/revision/latest/scale-to-width-down/800?cb=20201230090851" },
            Card { id: "honami_155", name: "Grateful For Courage", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cc/Grateful_For_Courage_T.png/revision/latest/scale-to-width-down/800?cb=20210110045409" },
            Card { id: "meiko_156", name: "Third Senpai", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bb/Third_Senpai_T.png/revision/latest/scale-to-width-down/800?cb=20210110045857" },
            Card { id: "ichika_157", name: "Smiling Once More", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/52/Smiling_Once_More_T.png/revision/latest/scale-to-width-down/800?cb=20210110050055" },
            Card { id: "saki_158", name: "Unseen Assistance", character: "Saki Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cc/Unseen_Assistance_T.png/revision/latest/scale-to-width-down/800?cb=20210110045045" },
            Card { id: "shiho_159", name: "Varied Kindness", character: "Shiho Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5c/Varied_Kindness.png/revision/latest/scale-to-width-down/800?cb=20210110044813" },
            Card { id: "shizuku_160", name: "I'm Not Just Anyone, I'm \"Me\"", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3e/I%27m_Not_Just_Anyone%2C_I%27m_%22Me%22_T.png/revision/latest/scale-to-width-down/800?cb=20210121093417" },
            Card { id: "luka_161", name: "A New Member Arrives♪", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/A_New_Member_Arrives%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20210121095447" },
            Card { id: "airi_162", name: "Sweet Moment", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/05/Sweet_Moment_T.png/revision/latest/scale-to-width-down/800?cb=20251221104553" },
            Card { id: "haruka_163", name: "An Idol's Duty", character: "Haruka Kiritani", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c8/An_Idol%27s_Duty_T.png/revision/latest/scale-to-width-down/800?cb=20210121095355" },
            Card { id: "minori_164", name: "Positive Flower", character: "Minori Hanasato", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2c/Positive_Flower.png/revision/latest/scale-to-width-down/800?cb=20210121084941" },
            Card { id: "toya_165", name: "Maybe Someday", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/68/Maybe_Someday_T.png/revision/latest/scale-to-width-down/800?cb=20210130125942" },
            Card { id: "akito_166", name: "Waiting For You", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e7/Waiting_For_You_T.png/revision/latest/scale-to-width-down/800?cb=20210130125810" },
            Card { id: "an_167", name: "Intimate Feeling", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6e/Intimate_Feeling_T.png/revision/latest/scale-to-width-down/800?cb=20210130125731" },
            Card { id: "kohane_168", name: "Gloomy Night", character: "Kohane Azusawa", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ef/Gloomy_Night_T.png/revision/latest/scale-to-width-down/800?cb=20210129131602" },
            Card { id: "len_169", name: "Sentimental Melody", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/51/Sentimental_Melody.png/revision/latest/scale-to-width-down/800?cb=20210129131242" },
            Card { id: "shiho_170", name: "Bonds And Grief", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Bonds_And_Grief_T.png/revision/latest/scale-to-width-down/800?cb=20210208085534" },
            Card { id: "rin_171", name: "Cupid Of Friendship", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/84/Cupid_Of_Friendship_T.png/revision/latest/scale-to-width-down/800?cb=20210208091918" },
            Card { id: "honami_172", name: "Welcome To The Nightmare", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3b/Welcome_To_The_Nightmare_T.png/revision/latest/scale-to-width-down/800?cb=20210208092256" },
            Card { id: "tsukasa_173", name: "I'll Introduce You!", character: "Tsukasa Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/03/I%27ll_Introduce_You%21_T.png/revision/latest/scale-to-width-down/800?cb=20210209063736" },
            Card { id: "rui_174", name: "Beastly Madness", character: "Rui Kamishiro", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b7/Beastly_Madness.png/revision/latest/scale-to-width-down/800?cb=20210209063924" },
            Card { id: "ena_175", name: "I Don't Want To Give Up", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6b/I_Don%27t_Want_To_Give_Up_T.png/revision/latest/scale-to-width-down/800?cb=20210218063246" },
            Card { id: "mafuyu_175", name: "Thrown Words", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0c/Thrown_Words_T.png/revision/latest/scale-to-width-down/800?cb=20210218063542" },
            Card { id: "kanade_177", name: "From Feeling To Melody", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c7/From_Feeling_To_Melody_T.png/revision/latest/scale-to-width-down/800?cb=20210218063722" },
            Card { id: "rin_178", name: "The Reason We Met", character: "Kagamine Rin", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/2/21/The_Reason_We_Met_T.png/revision/latest/scale-to-width-down/800?cb=20210218063101" },
            Card { id: "mizuki_179", name: "Trust You", character: "Mizuki Akiyama", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cf/Trust_You.png/revision/latest/scale-to-width-down/800?cb=20210218044113" },
            Card { id: "emu_180", name: "An Irreplaceable Smile", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1b/An_Irreplaceable_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20210228084706" },
            Card { id: "nene_181", name: "Messenger Of Feelings", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Messenger_Of_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20210228084439" },
            Card { id: "rui_182", name: "The Fire Within", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1c/The_Fire_Within_T.png/revision/latest/scale-to-width-down/800?cb=20210228084327" },
            Card { id: "len_183", name: "In The Best Way Possible!", character: "Kagamine Len", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b5/In_The_Best_Way_Possible%21_T.png/revision/latest/scale-to-width-down/800?cb=20210228085024" },
            Card { id: "tsukasa_184", name: "Balloon Presenter", character: "Tsukasa Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b5/Balloon_Presenter.png/revision/latest/scale-to-width-down/800?cb=20210228084912" },
            Card { id: "saki_185", name: "The Best Doll Festival!", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0c/The_Best_Doll_Festival%21_T.png/revision/latest/scale-to-width-down/800?cb=20210310053301" },
            Card { id: "tsukasa_186", name: "Big Brother's Agony", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4f/Big_Brother%27s_Agony_T.png/revision/latest/scale-to-width-down/800?cb=20210310053530" },
            Card { id: "toya_187", name: "A Bond Between Siblings", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fc/A_Bond_Between_Siblings_T.png/revision/latest/scale-to-width-down/800?cb=20210310055136" },
            Card { id: "luka_188", name: "A Happy Doll Festival♪", character: "Megurine Luka", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/63/A_Happy_Doll_Festival%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20210310055814" },
            Card { id: "honami_189", name: "Even Though I Shouldn't...", character: "Honami Mochizuki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7a/Even_Though_I_Shouldn%27t....png/revision/latest/scale-to-width-down/800?cb=20210310063503" },
            Card { id: "minori_190", name: "For \"Your\" Sake", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c2/For_%22Your%22_Sake_T.png/revision/latest/scale-to-width-down/800?cb=20210322060451" },
            Card { id: "haruka_191", name: "You Deserve It", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/09/You_Deserve_It_T.png/revision/latest/scale-to-width-down/800?cb=20210322060544" },
            Card { id: "shizuku_192", name: "Meeoow~?", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/67/Meeoow~%3F_T.png/revision/latest/scale-to-width-down/800?cb=20210322060534" },
            Card { id: "luka_193", name: "An Idol's Knowledge", character: "Megurine Luka", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/15/An_Idol%27s_Knowledge_T.png/revision/latest/scale-to-width-down/800?cb=20210322060537" },
            Card { id: "airi_194", name: "What I Can Do For Them", character: "Airi Momoi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fb/What_I_Can_Do_For_Them.png/revision/latest/scale-to-width-down/800?cb=20251221104819" },
            Card { id: "kanade_195", name: "The Dream I Saw Will One Day", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bc/The_Dream_I_Saw_Will_One_Day_T.png/revision/latest/scale-to-width-down/800?cb=20210403030456" },
            Card { id: "mafuyu_196", name: "Dive Into Me", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c8/Dive_Into_Me_T.png/revision/latest/scale-to-width-down/800?cb=20210403030859" },
            Card { id: "ichika_197", name: "Hoping For Clear Skies", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0b/Hoping_For_Clear_Skies_T.png/revision/latest/scale-to-width-down/800?cb=20210403031045" },
            Card { id: "miku_198", name: "An Evolving Tone", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e4/An_Evolving_Tone_T.png/revision/latest/scale-to-width-down/800?cb=20210403032010" },
            Card { id: "kohane_199", name: "Chasing After Everyone", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5a/Chasing_After_Everyone_T.png/revision/latest/scale-to-width-down/800?cb=20210403032804" },
            Card { id: "minori_200", name: "Expanding Circle Of Friendship", character: "Minori Hanasato", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8a/Expanding_Circle_Of_Friendship_T.png/revision/latest/scale-to-width-down/800?cb=20210403034624" },
            Card { id: "kanade_201", name: "This Spring, With You...", character: "Kanade Yoisaki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ed/This_Spring%2C_With_You....png/revision/latest/scale-to-width-down/800?cb=20210403024242" },
            Card { id: "mizuki_202", name: "Feelings That I've Realized", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Feelings_That_I%27ve_Realized_T.png/revision/latest/scale-to-width-down/800?cb=20210411060020" },
            Card { id: "meiko_203", name: "Necessary Distance", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Necessary_Distance_T.png/revision/latest/scale-to-width-down/800?cb=20210411060027" },
            Card { id: "ena_204", name: "Mystery Tour Baptism?", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/95/Mystery_Tour_Baptism%3F_T.png/revision/latest/scale-to-width-down/800?cb=20210411070737" },
            Card { id: "kanade_205", name: "Ephemerality And Beauty", character: "Kanade Yoisaki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e0/Ephemerality_And_Beauty_T.png/revision/latest/scale-to-width-down/800?cb=20210411060033" },
            Card { id: "mafuyu_206", name: "Encounter At A Closed School", character: "Mafuyu Asahina", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7b/Encounter_At_A_Closed_School.png/revision/latest/scale-to-width-down/800?cb=20210411060041" },
            Card { id: "shiho_207", name: "The Answer I Found", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/43/The_Answer_I_Found_T.png/revision/latest/scale-to-width-down/800?cb=20210421120123" },
            Card { id: "honami_208", name: "Unseen Feelings", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f5/Unseen_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20210421120130" },
            Card { id: "saki_209", name: "Chatting By The Window", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9c/Chatting_By_The_Window_T.png/revision/latest/scale-to-width-down/800?cb=20210421120137" },
            Card { id: "ichika_210", name: "My Feelings, Your Heart", character: "Ichika Hoshino", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b2/My_Feelings%2C_Your_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20210421120145" },
            Card { id: "meiko_211", name: "Looking For Answers", character: "MEIKO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b1/Looking_For_Answers.png/revision/latest/scale-to-width-down/800?cb=20210421115400" },
            Card { id: "akito_212", name: "A Night Of Defeat", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/50/A_Night_Of_Defeat_T.png/revision/latest/scale-to-width-down/800?cb=20210430133902" },
            Card { id: "an_213", name: "Because We're Teammates", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e5/Because_We%27re_Teammates_T.png/revision/latest/scale-to-width-down/800?cb=20210430133908" },
            Card { id: "kaito_214", name: "A Lively DJ Appears?", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/00/A_Lively_DJ_Appears%3F_T.png/revision/latest/scale-to-width-down/800?cb=20210430133945" },
            Card { id: "kohane_215", name: "Wanting To Grow Together", character: "Kohane Azusawa", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7e/Wanting_To_Grow_Together_T.png/revision/latest/scale-to-width-down/800?cb=20210430133917" },
            Card { id: "toya_216", name: "As Your Partner", character: "Toya Aoyagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/de/As_Your_Partner.png/revision/latest/scale-to-width-down/800?cb=20210430122023" },
            Card { id: "ena_217", name: "Outstretched Hand", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/78/Outstretched_Hand_T.png/revision/latest/scale-to-width-down/800?cb=20210510062103" },
            Card { id: "airi_218", name: "Unyielding Indomitable Spirit", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/39/Unyielding_Indomitable_Spirit_T.png/revision/latest/scale-to-width-down/800?cb=20251221104930" },
            Card { id: "mizuki_219", name: "Between Feelings And Reality", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/33/Between_Feelings_And_Reality_T.png/revision/latest/scale-to-width-down/800?cb=20210510060043" },
            Card { id: "rui_220", name: "Runaway Thought Process", character: "Rui Kamishiro", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6e/Runaway_Thought_Process_T.png/revision/latest/scale-to-width-down/800?cb=20210510060616" },
            Card { id: "luka_221", name: "Fairy Lantern♪", character: "Megurine Luka", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Fairy_Lantern%E2%99%AA.png/revision/latest/scale-to-width-down/800?cb=20210510060809" },
            Card { id: "haruka_222", name: "In The Face Of \"What I Love\"", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5e/In_The_Face_Of_%22What_I_Love%22_T.png/revision/latest/scale-to-width-down/800?cb=20210521061938" },
            Card { id: "shizuku_223", name: "An Invitation To Relax", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/79/An_Invitation_To_Relax_T.png/revision/latest/scale-to-width-down/800?cb=20210521061516" },
            Card { id: "minori_224", name: "Passionate Call!", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a3/Passionate_Call%21_T.png/revision/latest/scale-to-width-down/800?cb=20210521061408" },
            Card { id: "meiko_225", name: "A New Face Who Looks Good In Red!", character: "MEIKO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6c/A_New_Face_Who_Looks_Good_In_Red%21_T.png/revision/latest/scale-to-width-down/800?cb=20210521060813" },
            Card { id: "airi_226", name: "Perfect Sweets", character: "Airi Momoi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fe/Perfect_Sweets.png/revision/latest/scale-to-width-down/800?cb=20251221105023" },
            Card { id: "toya_227", name: "A Love Song Dedicated To You", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bc/A_Love_Song_Dedicated_To_You_T.png/revision/latest/scale-to-width-down/800?cb=20210531075135" },
            Card { id: "rui_228", name: "Fantastic Planner", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/eb/Fantastic_Planner_T.png/revision/latest/scale-to-width-down/800?cb=20210531075328" },
            Card { id: "len_229", name: "Sparkling Curiosity☆", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/25/Sparkling_Curiosity%E2%98%86_T.png/revision/latest/scale-to-width-down/800?cb=20210531075437" },
            Card { id: "akito_230", name: "Bask In Happiness", character: "Akito Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Bask_In_Happiness_T.png/revision/latest/scale-to-width-down/800?cb=20210531075546" },
            Card { id: "an_231", name: "Last-Minute Dancer", character: "An Shiraishi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/ba/Last-Minute_Dancer.png/revision/latest/scale-to-width-down/800?cb=20210531075627" },
            Card { id: "tsukasa_232", name: "The Outcome Of My Choice", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/da/The_Outcome_Of_My_Choice_T.png/revision/latest/scale-to-width-down/800?cb=20220522170249" },
            Card { id: "emu_233", name: "Our Feelings Become One", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0f/Our_Feelings_Become_One_T.png/revision/latest/scale-to-width-down/800?cb=20220522170448" },
            Card { id: "nene_234", name: "The Confidence You Gave Me", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a6/The_Confidence_You_Gave_Me_T.png/revision/latest/scale-to-width-down/800?cb=20220522170843" },
            Card { id: "rin_235", name: "Smile Night Time!", character: "Kagamine Rin", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5d/Smile_Night_Time%21_T.png/revision/latest/scale-to-width-down/800?cb=20220522171134" },
            Card { id: "kaito_236", name: "A Cheshire Smile", character: "KAITO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/39/A_Cheshire_Smile.png/revision/latest/scale-to-width-down/800?cb=20220522171159" },
            Card { id: "kanade_237", name: "Flowerbed of Memories", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e7/Flowerbed_of_Memories_T.png/revision/latest/scale-to-width-down/800?cb=20210621063355" },
            Card { id: "luka_238", name: "Doing Things My Own Way", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/38/Doing_Things_My_Own_Way_T.png/revision/latest/scale-to-width-down/800?cb=20210621063211" },
            Card { id: "mafuyu_239", name: "Break Into A Smile", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a2/Break_Into_A_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20210621062631" },
            Card { id: "mizuki_240", name: "Taking A Lost Hand", character: "Mizuki Akiyama", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9f/Taking_A_Lost_Hand_T.png/revision/latest/scale-to-width-down/800?cb=20210621063900" },
            Card { id: "ena_241", name: "Please, Put It Into Words", character: "Ena Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/90/Please%2C_Put_It_Into_Words.png/revision/latest/scale-to-width-down/800?cb=20210621062817" },
            Card { id: "haruka_242", name: "Someday, I'll Deliver", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/73/Someday%2C_I%27ll_Deliver_T.png/revision/latest/scale-to-width-down/800?cb=20210630103507" },
            Card { id: "airi_243", name: "To You Who Wants To Be An Idol", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/27/To_You_Who_Wants_To_Be_An_Idol_T.png/revision/latest/scale-to-width-down/800?cb=20251221105152" },
            Card { id: "saki_244", name: "The Feelings We've Realized", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c6/The_Feelings_We%27ve_Realized_T.png/revision/latest/scale-to-width-down/800?cb=20210630094918" },
            Card { id: "rin_245", name: "A Tomboyish Melody", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c9/A_Tomboyish_Melody_T.png/revision/latest/scale-to-width-down/800?cb=20210630105458" },
            Card { id: "shiho_246", name: "Lunchtime Chat", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/68/Lunchtime_Chat_T.png/revision/latest/scale-to-width-down/800?cb=20210630105112" },
            Card { id: "honami_247", name: "Thinking About Friends", character: "Honami Mochizuki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/63/Thinking_About_Friends_T.png/revision/latest/scale-to-width-down/800?cb=20210630082006" },
            Card { id: "ichika_248", name: "An Umbrella Waiting For Clear Skies", character: "Ichika Hoshino", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a5/An_Umbrella_Waiting_For_Clear_Skies.png/revision/latest/scale-to-width-down/800?cb=20210630081917" },
            Card { id: "kohane_249", name: "Awakening My Inner Strength", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/45/Awakening_My_Inner_Strength_T.png/revision/latest/scale-to-width-down/800?cb=20210709083422" },
            Card { id: "an_250", name: "Words For My Partner", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d2/Words_For_My_Partner_T.png/revision/latest/scale-to-width-down/800?cb=20210709084833" },
            Card { id: "meiko_251", name: "Talking Coffee Time", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/88/Talking_Coffee_Time_T.png/revision/latest/scale-to-width-down/800?cb=20210709090324" },
            Card { id: "toya_252", name: "Respect For My Teammates", character: "Toya Aoyagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0e/Respect_For_My_Teammates_T.png/revision/latest/scale-to-width-down/800?cb=20210709091955" },
            Card { id: "rin_253", name: "Pop Out SEKAI", character: "Kagamine Rin", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/da/Pop_Out_SEKAI.png/revision/latest/scale-to-width-down/800?cb=20210709091647" },
            Card { id: "akito_254", name: "Unchanging Summer Festival", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/13/Unchanging_Summer_Festival_T.png/revision/latest/scale-to-width-down/800?cb=20210720191632" },
            Card { id: "ena_255", name: "Distant Summer Festival", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1d/Distant_Summer_Festival_T.png/revision/latest/scale-to-width-down/800?cb=20210720135529" },
            Card { id: "len_256", name: "My Dancing Shoes!", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3b/My_Dancing_Shoes%21_T.png/revision/latest/scale-to-width-down/800?cb=20210720191948" },
            Card { id: "airi_257", name: "That's So Unfair!", character: "Airi Momoi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0a/That%27s_So_Unfair%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221105327" },
            Card { id: "mizuki_258", name: "Summer Night Festival", character: "Mizuki Akiyama", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1a/Summer_Night_Festival.png/revision/latest/scale-to-width-down/800?cb=20210720191021" },
            Card { id: "honami_259", name: "Swimming Lessons in the Sea", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0e/Swimming_Lessons_in_the_Sea_T.png/revision/latest/scale-to-width-down/800?cb=20210731070852" },
            Card { id: "saki_260", name: "Magic Show Assistant!", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Magic_Show_Assistant%21_T.png/revision/latest/scale-to-width-down/800?cb=20210731070949" },
            Card { id: "emu_261", name: "The Barbeque Magistrate?!", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c8/The_Barbeque_Magistrate%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20210731071102" },
            Card { id: "miku_262", name: "Where Could The Big Shell Be?", character: "Hatsune Miku", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Where_Could_The_Big_Shell_Be%3F_T.png/revision/latest/scale-to-width-down/800?cb=20210731071227" },
            Card { id: "kohane_263", name: "Sea Glass Full Of Feelings", character: "Kohane Azusawa", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e5/Sea_Glass_Full_Of_Feelings.png/revision/latest/scale-to-width-down/800?cb=20210731065458" },
            Card { id: "airi_264", name: "Full Power! Happy Everyday!", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/26/Full_Power%21_Happy_Everyday%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221105439" },
            Card { id: "len_265", name: "Prince Of The Stage", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Prince_Of_The_Stage_T.png/revision/latest/scale-to-width-down/800?cb=20210810132029" },
            Card { id: "haruka_266", name: "Together With Our Little Fans", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ef/Together_With_Our_Little_Fans_T.png/revision/latest/scale-to-width-down/800?cb=20210810131938" },
            Card { id: "shizuku_267", name: "Secret Negotiation", character: "Shizuku Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/67/Secret_Negotiation_T.png/revision/latest/scale-to-width-down/800?cb=20210810131854" },
            Card { id: "minori_268", name: "The Hasty Messenger", character: "Minori Hanasato", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3d/The_Hasty_Messenger.png/revision/latest/scale-to-width-down/800?cb=20210810131756" },
            Card { id: "nene_269", name: "Celebrate With Fireworks", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/57/Celebrate_With_Fireworks_T.png/revision/latest/scale-to-width-down/800?cb=20210820071456" },
            Card { id: "rui_270", name: "Backstage Alchemist", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/48/Backstage_Alchemist_T.png/revision/latest/scale-to-width-down/800?cb=20210820071409" },
            Card { id: "luka_271", name: "Longing For The Sea", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/08/Longing_For_The_Sea_T.png/revision/latest/scale-to-width-down/800?cb=20210820071315" },
            Card { id: "kaito_272", name: "The Troupe Leader's Day Off", character: "KAITO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/The_Troupe_Leader%27s_Day_Off_T.png/revision/latest/scale-to-width-down/800?cb=20210820071234" },
            Card { id: "emu_273", name: "The Smiles I Want to Protect", character: "Emu Otori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/The_Smiles_I_Want_to_Protect.png/revision/latest/scale-to-width-down/800?cb=20210820071154" },
            Card { id: "shizuku_274", name: "The Same Dango As That Day", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e0/The_Same_Dango_As_That_Day_T.png/revision/latest/scale-to-width-down/800?cb=20210831124818" },
            Card { id: "shiho_275", name: "What Made My Sadness Go Away", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/24/What_Made_My_Sadness_Go_Away_T.png/revision/latest/scale-to-width-down/800?cb=20210831124854" },
            Card { id: "meiko_276", name: "Use A Rabbit As A Springboard?!", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bb/Use_A_Rabbit_As_A_Springboard%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20210831124956" },
            Card { id: "miku_277", name: "Rooftop Chat", character: "Hatsune Miku", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8b/Rooftop_Chat_T.png/revision/latest/scale-to-width-down/800?cb=20210831124731" },
            Card { id: "mafuyu_278", name: "Looking Up At The Same Moon", character: "Mafuyu Asahina", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/91/Looking_Up_At_The_Same_Moon.png/revision/latest/scale-to-width-down/800?cb=20210831124654" },
            Card { id: "ichika_279", name: "Star Piece Connection", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/61/Star_Piece_Connection_T.png/revision/latest/scale-to-width-down/800?cb=20210911032143" },
            Card { id: "kaito_280", name: "Conversing Through Sound Alone", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d5/Conversing_Through_Sound_Alone_T.png/revision/latest/scale-to-width-down/800?cb=20220522171516" },
            Card { id: "honami_281", name: "Figuring Out What I Can Do", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/dc/Figuring_Out_What_I_Can_Do_T.png/revision/latest/scale-to-width-down/800?cb=20220522171607" },
            Card { id: "shiho_282", name: "We're Doing A Debrief Right After", character: "Shiho Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/b/ba/We%27re_Doing_A_Debrief_Right_After_T.png/revision/latest/scale-to-width-down/800?cb=20220522171430" },
            Card { id: "saki_283", name: "Cookie Cheer", character: "Saki Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/76/Cookie_Cheer.png/revision/latest/scale-to-width-down/800?cb=20220522171315" },
            Card { id: "mafuyu_284", name: "Memories Of Warm Affection", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/ba/Memories_Of_Warm_Affection_T.png/revision/latest/scale-to-width-down/800?cb=20210922234155" },
            Card { id: "mizuki_285", name: "A Moment's Rest", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ef/A_Moment%27s_Rest_T.png/revision/latest/scale-to-width-down/800?cb=20210922234626" },
            Card { id: "rin_286", name: "The Girl From The Album", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2c/The_Girl_From_The_Album_T.png/revision/latest/scale-to-width-down/800?cb=20210922234755" },
            Card { id: "ena_287", name: "A Cancelled Message", character: "Ena Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/59/A_Cancelled_Message_T.png/revision/latest/scale-to-width-down/800?cb=20210922233522" },
            Card { id: "kanade_288", name: "Awkward Tea Time", character: "Kanade Yoisaki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ee/Awkward_Tea_Time.png/revision/latest/scale-to-width-down/800?cb=20210922232925" },
            Card { id: "miku_289", name: "Where Feelings Come Together", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5d/Where_Feelings_Come_Together_T.png/revision/latest/scale-to-width-down/800?cb=20211001234441" },
            Card { id: "ichika_290", name: "The Starry Sky I Saw", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/da/The_Starry_Sky_I_Saw_T.png/revision/latest/scale-to-width-down/800?cb=20211001234528" },
            Card { id: "minori_blessings", name: "Blessings From My Friends", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/53/Blessings_From_My_Friends_T.png/revision/latest/scale-to-width-down/800?cb=20211001233144" },
            Card { id: "kohane_292", name: "Emu Style? The Art Of Dancing!", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b2/Emu_Style%3F_The_Art_Of_Dancing%21_T.png/revision/latest/scale-to-width-down/800?cb=20211001233624" },
            Card { id: "tsukasa_293", name: "Backstage Encouragement", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cf/Backstage_Encouragement_T.png/revision/latest/scale-to-width-down/800?cb=20211001233913" },
            Card { id: "kanade_294", name: "The World Shown Through Music", character: "Kanade Yoisaki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3a/The_World_Shown_Through_Music_T.png/revision/latest/scale-to-width-down/800?cb=20211001232723" },
            Card { id: "haruka_295", name: "Happy Birthday!!", character: "Haruka Kiritani", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/d/df/Happy_Birthday%21%21_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20211017155419" },
            Card { id: "an_296", name: "Over The Fence", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/ba/Over_The_Fence_T.png/revision/latest/scale-to-width-down/800?cb=20211011082401" },
            Card { id: "toya_297", name: "Faith In Believing", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/61/Faith_In_Believing_T.png/revision/latest/scale-to-width-down/800?cb=20211011152847" },
            Card { id: "miku_298", name: "Even What You Don't Want To Hear", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/78/Even_What_You_Don%27t_Want_To_Hear_T.png/revision/latest/scale-to-width-down/800?cb=20211011083136" },
            Card { id: "len_299", name: "Even Though She's My Partner", character: "Kagamine Len", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6c/Even_Though_She%27s_My_Partner_T.png/revision/latest/scale-to-width-down/800?cb=20240330175816" },
            Card { id: "akito_300", name: "A Choice To Be Proud Of", character: "Akito Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6f/A_Choice_To_Be_Proud_Of.png/revision/latest/scale-to-width-down/800?cb=20211011081541" },
            Card { id: "rui_300", name: "Longing for the Old Days", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/46/Longing_for_the_Old_Days_T.png/revision/latest/scale-to-width-down/800?cb=20211021090913" },
            Card { id: "emu_301", name: "Ju-Ju-Ju-Juuump!", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/93/Ju-Ju-Ju-Juuump%21_T.png/revision/latest/scale-to-width-down/800?cb=20211021074539" },
            Card { id: "nene_302", name: "A Shy Visitor", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/28/A_Shy_Visitor_T.png/revision/latest/scale-to-width-down/800?cb=20211021062846" },
            Card { id: "tsukasa_304", name: "An Officer's Crisis", character: "Tsukasa Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/8/87/An_Officer%27s_Crisis_T.png/revision/latest/scale-to-width-down/800?cb=20211021062957" },
            Card { id: "rin_305", name: "Intelligent City Girl", character: "Kagamine Rin", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9b/Intelligent_City_Girl.png/revision/latest/scale-to-width-down/800?cb=20211021063047" },
            Card { id: "honami_306", name: "Happy Birthday!!", character: "Honami Mochizuki", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c2/Happy_Birthday%21%21_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20211027003216" },
            Card { id: "mizuki_307", name: "Reverse Hermit", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/90/Reverse_Hermit_T.png/revision/latest/scale-to-width-down/800?cb=20211031111824" },
            Card { id: "ena_308", name: "Hermit Searcher", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Hermit_Searcher_T.png/revision/latest/scale-to-width-down/800?cb=20211031112131" },
            Card { id: "kanade_309", name: "What The Hanged Girl Saw", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d2/What_The_Hanged_Girl_Saw_T.png/revision/latest/scale-to-width-down/800?cb=20211031112242" },
            Card { id: "meiko_310", name: "The Scales Of Justice", character: "MEIKO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/2/27/The_Scales_Of_Justice_T.png/revision/latest/scale-to-width-down/800?cb=20211031112352" },
            Card { id: "mafuyu_311", name: "The Staff Of Guidance", character: "Mafuyu Asahina", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/54/The_Staff_Of_Guidance.png/revision/latest/scale-to-width-down/800?cb=20211031112422" },
            Card { id: "meiko_312", name: "Happy Anniversary!!", character: "MEIKO", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/7/75/Happy_Anniversary%21%21_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20211104234945" },
            Card { id: "honami_313", name: "Because You're Our Dear Friend", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6b/Because_You%27re_Our_Dear_Friend_T.png/revision/latest/scale-to-width-down/800?cb=20211112180913" },
            Card { id: "shiho_314", name: "Hurtful Words", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2e/Hurtful_Words_T.png/revision/latest/scale-to-width-down/800?cb=20211112180859" },
            Card { id: "saki_315", name: "For Our Next Show!", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0d/For_Our_Next_Show%21_T.png/revision/latest/scale-to-width-down/800?cb=20211112180846" },
            Card { id: "ichika_316", name: "Our New Song's Goal", character: "Ichika Hoshino", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c9/Our_New_Song%27s_Goal_T.png/revision/latest/scale-to-width-down/800?cb=20211111165216" },
            Card { id: "len_317", name: "Putting Feelings Into Action", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/11/Putting_Feelings_Into_Action.png/revision/latest/scale-to-width-down/800?cb=20211111165057" },
            Card { id: "akito_318", name: "Happy Birthday!!", character: "Akito Shinonome", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ee/Happy_Birthday%21%21_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20211120112712" },
            Card { id: "kohane_319", name: "A Secret Between Us", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f7/A_Secret_Between_Us_T.png/revision/latest/scale-to-width-down/800?cb=20211120061614" },
            Card { id: "luka_320", name: "Reassuring Words", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/85/Reassuring_Words_T.png/revision/latest/scale-to-width-down/800?cb=20211120061812" },
            Card { id: "haruka_321", name: "A Street-style Idol?!", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bd/A_Street-style_Idol%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20211120062005" },
            Card { id: "an_322", name: "Peak Excitement!", character: "An Shiraishi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/67/Peak_Excitement%21_T.png/revision/latest/scale-to-width-down/800?cb=20211120062146" },
            Card { id: "shizuku_323", name: "A Night Date At PXL", character: "Shizuku Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8e/A_Night_Date_At_PXL.png/revision/latest/scale-to-width-down/800?cb=20211120062245" },
            Card { id: "mafuyu_324", name: "Under The First Snow", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/87/Under_The_First_Snow_T.png/revision/latest/scale-to-width-down/800?cb=20211130074053" },
            Card { id: "ichika_325", name: "CD Encounter", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8a/CD_Encounter_T.png/revision/latest/scale-to-width-down/800?cb=20211130074159" },
            Card { id: "miku_326", name: "Straightforward Lyrics", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b5/Straightforward_Lyrics_T.png/revision/latest/scale-to-width-down/800?cb=20211130074332" },
            Card { id: "kanade_327", name: "The Usual Ramen", character: "Kanade Yoisaki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b2/The_Usual_Ramen_T.png/revision/latest/scale-to-width-down/800?cb=20211130074427" },
            Card { id: "honami_328", name: "For My Dear Childhood Friends", character: "Honami Mochizuki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3a/For_My_Dear_Childhood_Friends.png/revision/latest/scale-to-width-down/800?cb=20211130074501" },
            Card { id: "shizuku_329", name: "Happy Birthday!!", character: "Shizuku Hinomori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/0/06/Happy_Birthday%21%21_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20211205204708" },
            Card { id: "minori_330", name: "Let's Do A Fan Meeting!", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/13/Let%27s_Do_A_Fan_Meeting%21_T.png/revision/latest/scale-to-width-down/800?cb=20211210075442" },
            Card { id: "airi_331", name: "Together With Our Fans!", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Together_With_Our_Fans%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221105527" },
            Card { id: "shizuku_332", name: "Have A Homemade Rice Ball ♪", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e2/Have_A_Homemade_Rice_Ball_%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20211210075725" },
            Card { id: "kaito_333", name: "Idol / Manager?!", character: "KAITO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d1/Idol_-_Manager%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20211210075912" },
            Card { id: "haruka_334", name: "Present For You!", character: "Haruka Kiritani", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a8/Present_for_you%21.png/revision/latest/scale-to-width-down/800?cb=20211210080614" },
            Card { id: "rin_335", name: "The Arrogant Princess", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e0/The_Arrogant_Princess_T.png/revision/latest/scale-to-width-down/800?cb=20211213064909" },
            Card { id: "len_336", name: "The Twin Servant", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0e/The_Twin_Servant_T.png/revision/latest/scale-to-width-down/800?cb=20211213065144" },
            Card { id: "luka_337", name: "The Madly Envious Tailor", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/db/The_Madly_Envious_Tailor_T.png/revision/latest/scale-to-width-down/800?cb=20211213065650" },
            Card { id: "meiko_338", name: "The Evil Food Eater", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4b/The_Evil_Food_Eater_T.png/revision/latest/scale-to-width-down/800?cb=20211213070609" },
            Card { id: "kaito_339", name: "The Greedy Judge", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/63/The_Greedy_Judge_T.png/revision/latest/scale-to-width-down/800?cb=20211213071446" },
            Card { id: "miku_340", name: "The Slothful, Sleepless Widow", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3d/The_Slothful%2C_Sleepless_Widow.png/revision/latest/scale-to-width-down/800?cb=20211213073313" },
            Card { id: "toya_341", name: "Outdoor Cooking!", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5d/Outdoor_Cooking%21_T.png/revision/latest/scale-to-width-down/800?cb=20211220152104" },
            Card { id: "akito_342", name: "A Winter Evening Chat", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a2/A_Winter_Evening_Chat_T.png/revision/latest/scale-to-width-down/800?cb=20211220152241" },
            Card { id: "an_343", name: "BBQ With Everyone♪", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/eb/BBQ_With_Everyone%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20211220152346" },
            Card { id: "luka_344", name: "Here Comes The Free Spirit!", character: "Megurine Luka", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b9/Here_Comes_The_Free_Spirit%21_T.png/revision/latest/scale-to-width-down/800?cb=20211220151809" },
            Card { id: "kohane_345", name: "Warm Camping Style", character: "Kohane Azusawa", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Warm_Camping_Style.png/revision/latest/scale-to-width-down/800?cb=20211220151711" },
            Card { id: "rin_346", name: "Happy Anniversary!!", character: "Kagamine Rin", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6e/Happy_Anniversary%21%21_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20211227221523" },
            Card { id: "len_347", name: "Happy Anniversary!!", character: "Kagamine Len", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5b/Happy_Anniversary%21%21_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20211227221517" },
            Card { id: "nene_348", name: "Dazzling Dream Stage", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7c/Dazzling_Dream_Stage_T.png/revision/latest/scale-to-width-down/800?cb=20211231153559" },
            Card { id: "rui_349", name: "Endless Imagination & Challenges", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/12/Endless_Imagination_%26_Challenges_T.png/revision/latest/scale-to-width-down/800?cb=20211231153547" },
            Card { id: "haruka_350", name: "The Future We're Wishing For", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c5/The_Future_We%27re_Wishing_For_T.png/revision/latest/scale-to-width-down/800?cb=20211231153642" },
            Card { id: "honami_351", name: "How to Spend New Year's Eve", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/65/How_to_Spend_New_Year%27s_Eve_T.png/revision/latest/scale-to-width-down/800?cb=20211231153720" },
            Card { id: "kohane_352", name: "With The First Sunrise At My Back", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ae/With_The_First_Sunrise_At_My_Back_T.png/revision/latest/scale-to-width-down/800?cb=20211231153626" },
            Card { id: "miku_353", name: "The Top Karuta-Playing Idol?", character: "Hatsune Miku", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/13/The_Top_Karuta-Playing_Idol%3F_T.png/revision/latest/scale-to-width-down/800?cb=20211231153612" },
            Card { id: "shiho_354", name: "Sound & Calligraphy", character: "Shiho Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f7/Sound_%26_Calligraphy.png/revision/latest/scale-to-width-down/800?cb=20211231153825" },
            Card { id: "shiho_355", name: "Happy Birthday!!", character: "Shiho Hinomori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/6/66/Happy_Birthday%21%21_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20220108000553" },
            Card { id: "emu_356", name: "Private Emu's Investigating!", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/eb/Private_Emu%27s_Investigating%21_T.png/revision/latest/scale-to-width-down/800?cb=20230113004154" },
            Card { id: "tsukasa_357", name: "Dance! And! Sing!", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/35/Dance%21_And%21_Sing%21_T.png/revision/latest/scale-to-width-down/800?cb=20220112092252" },
            Card { id: "meiko_358", name: "Where Is The Crying Coming From?", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/22/Where_Is_The_Crying_Coming_From%3F_T.png/revision/latest/scale-to-width-down/800?cb=20230113022648" },
            Card { id: "nene_359", name: "I Thought It Was Game Over", character: "Nene Kusanagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d6/I_Thought_It_Was_Game_Over_T.png/revision/latest/scale-to-width-down/800?cb=20230113010336" },
            Card { id: "rui_360", name: "Rainbow☆Cast", character: "Rui Kamishiro", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3c/Rainbow%E2%98%86Cast.png/revision/latest/scale-to-width-down/800?cb=20220112093313" },
            Card { id: "kanade_361", name: "Faintly Glowing Elpis", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5c/Faintly_Glowing_Elpis_T.png/revision/latest/scale-to-width-down/800?cb=20220121202110" },
            Card { id: "mafuyu_362", name: "Elpis At The Depths Of Despair", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7d/Elpis_At_The_Depths_Of_Despair_T.png/revision/latest/scale-to-width-down/800?cb=20220121202050" },
            Card { id: "mizuki_363", name: "After Parties That Became A Regular Thing", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9a/After_Parties_That_Became_A_Regular_Thing_T.png/revision/latest/scale-to-width-down/800?cb=20220121202030" },
            Card { id: "ena_364", name: "Creating Something Worth Seeing", character: "Ena Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/65/Creating_Something_Worth_Seeing_T.png/revision/latest/scale-to-width-down/800?cb=20220121202010" },
            Card { id: "miku_365", name: "Watching Over Those First Feelings", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/50/Watching_Over_Those_First_Feelings.png/revision/latest/scale-to-width-down/800?cb=20220121191235" },
            Card { id: "mafuyu_366", name: "Happy Birthday!!", character: "Mafuyu Asahina", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1a/Happy_Birthday%21%21_%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20220126151319" },
            Card { id: "luka_367", name: "Happy Anniversary!!", character: "Megurine Luka", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c7/Happy_Anniversary%21%21_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20220129151359" },
            Card { id: "airi_368", name: "Baking Sweets in Secret", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1c/Baking_Sweets_in_Secret_T.png/revision/latest/scale-to-width-down/800?cb=20251221105637" },
            Card { id: "saki_369", name: "An Unexpected Phone Call", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/aa/An_Unexpected_Phone_Call_T.png/revision/latest/scale-to-width-down/800?cb=20220131152121" },
            Card { id: "emu_370", name: "Surprise☆For☆My☆Family", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/30/Surprise%E2%98%86For%E2%98%86My%E2%98%86Family_T.png/revision/latest/scale-to-width-down/800?cb=20220131151939" },
            Card { id: "rin_371", name: "Idol On Cake♪", character: "Kagamine Rin", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1f/Idol_On_Cake%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20220131151908" },
            Card { id: "shizuku_372", name: "Lady Valentine", character: "Shizuku Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e5/Lady_Valentine.png/revision/latest/scale-to-width-down/800?cb=20220131151218" },
            Card { id: "kohane_373", name: "The \"Legend\" We Came to Know", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1f/The_%22Legend%22_We_Came_to_Know_T.png/revision/latest/scale-to-width-down/800?cb=20220329203023" },
            Card { id: "toya_374", name: "Turning Excitement Into Words", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Turning_Excitement_Into_Words_T.png/revision/latest/scale-to-width-down/800?cb=20220329203920" },
            Card { id: "len_375", name: "Uncontrollable Curiosity", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/61/Uncontrollable_Curiosity_T.png/revision/latest/scale-to-width-down/800?cb=20220329204236" },
            Card { id: "an_376", name: "We're About To Open!", character: "An Shiraishi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6a/We%27re_About_To_Open%21_T.png/revision/latest/scale-to-width-down/800?cb=20220329202800" },
            Card { id: "akito_377", name: "Towards Legend", character: "Akito Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a4/Towards_Legend.png/revision/latest/scale-to-width-down/800?cb=20230807072532" },
            Card { id: "kanade_378", name: "Happy Birthday!!", character: "Kanade Yoisaki", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a2/Happy_Birthday%21%21_%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20220209151459" },
            Card { id: "kaito_379", name: "Happy Anniversary!!", character: "KAITO", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c0/Happy_Anniversary%21%21_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20220216220729" },
            Card { id: "shiho_380", name: "An Old Wish", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ad/An_Old_Wish_T.png/revision/latest/scale-to-width-down/800?cb=20220218141919" },
            Card { id: "ichika_381", name: "Did You Hear That?!", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/df/Did_You_Hear_That%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20220218141153" },
            Card { id: "kaito_382", name: "An Unfamiliar Liveliness", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/14/An_Unfamiliar_Liveliness_T.png/revision/latest/scale-to-width-down/800?cb=20220218142654" },
            Card { id: "saki_383", name: "Lessons From A Future Star", character: "Saki Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0e/Lessons_From_A_Future_Star_T.png/revision/latest/scale-to-width-down/800?cb=20220218151016" },
            Card { id: "honami_384", name: "Cool Rider Lady", character: "Honami Mochizuki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/03/Cool_Rider_Lady.png/revision/latest/scale-to-width-down/800?cb=20220218143119" },
            Card { id: "tsukasa_385", name: "An Emergency Meeting?!", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/aa/An_Emergency_Meeting%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20240117095827" },
            Card { id: "akito_386", name: "No Compromises When Making Chocolates", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/97/No_Compromises_When_Making_Chocolates_T.png/revision/latest/scale-to-width-down/800?cb=20230807074729" },
            Card { id: "mizuki_387", name: "Making Chocolates With Children", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/76/Making_Chocolates_With_Children_T.png/revision/latest/scale-to-width-down/800?cb=20220329200531" },
            Card { id: "shiho_388", name: "Filled With My \"Thanks\"", character: "Shiho Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cb/Filled_With_My_%22Thanks%22_T.png/revision/latest/scale-to-width-down/800?cb=20240630090755" },
            Card { id: "len_389", name: "Innocent Squire", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6b/Innocent_Squire.png/revision/latest/scale-to-width-down/800?cb=20260111061237" },
            Card { id: "kohane_390", name: "Happy Birthday!!", character: "Kohane Azusawa", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/9/94/Happy_Birthday%21%21_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20220302005238" },
            Card { id: "shizuku_391", name: "Feels Like Magic", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d5/Feels_Like_Magic_T.png/revision/latest/scale-to-width-down/800?cb=20230807085430" },
            Card { id: "minori_392", name: "Passionate Talk!", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8d/Passionate_Talk%21_T.png/revision/latest/scale-to-width-down/800?cb=20230807084736" },
            Card { id: "miku_393", name: "The SEKAI Dressing Room Is This Way♪", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/11/The_SEKAI_Dressing_Room_Is_This_Way%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20220714204439" },
            Card { id: "haruka_394", name: "Expressing \"Who We Are\"", character: "Haruka Kiritani", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c2/Expressing_%22Who_We_Are%22_T.png/revision/latest/scale-to-width-down/800?cb=20230807085216" },
            Card { id: "airi_395", name: "Mysterious Heart Witch", character: "Airi Momoi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c6/Mysterious_Heart_Witch.png/revision/latest/scale-to-width-down/800?cb=20251221105709" },
            Card { id: "airi_396", name: "Happy Birthday!!", character: "Airi Momoi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Happy_Birthday%21%21_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20251221105837" },
            Card { id: "ena_397", name: "Through Pain And Misery", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/86/Through_Pain_And_Misery_T.png/revision/latest/scale-to-width-down/800?cb=20220320070848" },
            Card { id: "kanade_398", name: "When The Sound Becomes Clear", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b8/When_The_Sound_Becomes_Clear_T.png/revision/latest/scale-to-width-down/800?cb=20220320070913" },
            Card { id: "rin_399", name: "Sending My Singing Voice", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fa/Sending_My_Singing_Voice_T.png/revision/latest/scale-to-width-down/800?cb=20220320070948" },
            Card { id: "mafuyu_400", name: "Colorful Recollection", character: "Mafuyu Asahina", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/17/Colorful_Recollection_T.png/revision/latest/scale-to-width-down/800?cb=20220320071009" },
            Card { id: "mizuki_401", name: "A Night With Just The Three Of Us", character: "Mizuki Akiyama", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a4/A_Night_With_Just_The_Three_Of_Us.png/revision/latest/scale-to-width-down/800?cb=20220320071019" },
            Card { id: "an_402", name: "Past Excitement", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7e/Past_Excitement_T.png/revision/latest/scale-to-width-down/800?cb=20220330144843" },
            Card { id: "toya_403", name: "Feelings That Were Buried", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f1/Feelings_That_Were_Buried_T.png/revision/latest/scale-to-width-down/800?cb=20220330144915" },
            Card { id: "miku_404", name: "Among The Petals Dancing In The Wind", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9f/Among_The_Petals_Dancing_In_The_Wind_T.png/revision/latest/scale-to-width-down/800?cb=20220330144412" },
            Card { id: "len_405", name: "Surrounded by Spring-Colored Sweets", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/85/Surrounded_by_Spring-Colored_Sweets_T.png/revision/latest/scale-to-width-down/800?cb=20220330144456" },
            Card { id: "luka_406", name: "Chalkboard Cherry Blossoms In Bloom", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/aa/Chalkboard_Cherry_Blossoms_In_Bloom_T.png/revision/latest/scale-to-width-down/800?cb=20220330144713" },
            Card { id: "kaito_407", name: "It's Okay, Everyone", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e2/It%27s_Okay%2C_Everyone_T.png/revision/latest/scale-to-width-down/800?cb=20220330144743" },
            Card { id: "meiko_408", name: "Spring Menu Tasting", character: "MEIKO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7c/Spring_Menu_Tasting_T.png/revision/latest/scale-to-width-down/800?cb=20220330144036" },
            Card { id: "rin_409", name: "Bloomy Idol♪", character: "Kagamine Rin", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8e/Bloomy_Idol%E2%99%AA.png/revision/latest/scale-to-width-down/800?cb=20220330143924" },
            Card { id: "tsukasa_410", name: "Star Melody", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ac/Star_Melody_T.png/revision/latest/scale-to-width-down/800?cb=20220411031134" },
            Card { id: "nene_411", name: "The Little Squirrels' Invitation", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/46/The_Little_Squirrels%27_Invitation_T.png/revision/latest/scale-to-width-down/800?cb=20220411032949" },
            Card { id: "rui_412", name: "Appreciating That Spirit", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/af/Appreciating_That_Spirit_T.png/revision/latest/scale-to-width-down/800?cb=20220411142214" },
            Card { id: "emu_413", name: "Operation Smile Was A Great Success!", character: "Emu Otori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/3/31/Operation_Smile_Was_A_Great_Success%21_T.png/revision/latest/scale-to-width-down/800?cb=20220411142203" },
            Card { id: "miku_414", name: "Become The Understudy!", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/51/Become_The_Understudy%21.png/revision/latest/scale-to-width-down/800?cb=20220411142156" },
            Card { id: "minori_415", name: "Happy Birthday!!", character: "Minori Hanasato", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bf/Happy_Birthday%21%21_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20220413232810" },
            Card { id: "ichika_416", name: "Before Thinking About It", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9e/Before_Thinking_About_It_T.png/revision/latest/scale-to-width-down/800?cb=20220421141555" },
            Card { id: "saki_417", name: "The Yummiest Drink!", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/60/The_Yummiest_Drink%21_T.png/revision/latest/scale-to-width-down/800?cb=20220421141543" },
            Card { id: "honami_418", name: "A Piece Of Kindness", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e6/A_Piece_Of_Kindness_T.png/revision/latest/scale-to-width-down/800?cb=20220421141841" },
            Card { id: "shiho_419", name: "How Things Develop From Here", character: "Shiho Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f8/How_Things_Develop_From_Here_T.png/revision/latest/scale-to-width-down/800?cb=20220421141829" },
            Card { id: "luka_420", name: "Precise Advice", character: "Megurine Luka", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5e/Precise_Advice.png/revision/latest/scale-to-width-down/800?cb=20220421141824" },
            Card { id: "ena_421", name: "Happy Birthday!!", character: "Ena Shinonome", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f5/Happy_Birthday%21%21_%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20220429151304" },
            Card { id: "haruka_422", name: "Perfect Premonition", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/65/Perfect_Premonition_T.png/revision/latest/scale-to-width-down/800?cb=20220430031731" },
            Card { id: "minori_vocal_range", name: "My First Vocal Range Check!", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/87/My_First_Vocal_Range_Check%21_T.png/revision/latest/scale-to-width-down/800?cb=20220430031809" },
            Card { id: "rin_424", name: "You Can Rely On Me More♪", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f9/You_Can_Rely_On_Me_More%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20220430031859" },
            Card { id: "miku_425", name: "How About Tickling?", character: "Hatsune Miku", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/68/How_About_Tickling%3F_T.png/revision/latest/scale-to-width-down/800?cb=20220430142651" },
            Card { id: "shizuku_426", name: "Completion Report!", character: "Shizuku Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8b/Completion_Report%21.png/revision/latest/scale-to-width-down/800?cb=20220430142559" },
            Card { id: "saki_427", name: "Happy Birthday!!", character: "Saki Tenma", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bd/Happy_Birthday%21%21_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20220508150504" },
            Card { id: "rui_428", name: "Brilliance At Twilight", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/96/Brilliance_At_Twilight_T.png/revision/latest/scale-to-width-down/800?cb=20220510030654" },
            Card { id: "mizuki_429", name: "Smell You Later!", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/75/Smell_You_Later%21_T.png/revision/latest/scale-to-width-down/800?cb=20220510030642" },
            Card { id: "luka_430", name: "What Do Kappas Like?", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/28/What_Do_Kappas_Like%3F_T.png/revision/latest/scale-to-width-down/800?cb=20220510030630" },
            Card { id: "akito_431", name: "There’s No Time To Lose!", character: "Akito Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7c/There%E2%80%99s_No_Time_To_Lose%21_T.png/revision/latest/scale-to-width-down/800?cb=20220510042803" },
            Card { id: "ena_432", name: "Behind The Scenes At The Sports Festival", character: "Ena Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ef/Behind_The_Scenes_At_The_Sports_Festival.png/revision/latest/scale-to-width-down/800?cb=20220510042816" },
            Card { id: "tsukasa_433", name: "Happy Birthday!!", character: "Tsukasa Tenma", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/1/10/Happy_Birthday%21%21_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20220516183611" },
            Card { id: "akito_434", name: "Newfound Enthusiasm", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4d/Newfound_Enthusiasm_T.png/revision/latest/scale-to-width-down/800?cb=20220520030330" },
            Card { id: "kohane_435", name: "I Got Praised ♪", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/28/I_Got_Praised_%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20220520030657" },
            Card { id: "kaito_436", name: "Delicious Pancakes For Everyone!", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/18/Delicious_Pancakes_For_Everyone%21_T.png/revision/latest/scale-to-width-down/800?cb=20220520030646" },
            Card { id: "toya_437", name: "Your Stomach Doesn't Lie", character: "Toya Aoyagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/11/Your_Stomach_Doesn%27t_Lie_T.png/revision/latest/scale-to-width-down/800?cb=20220520071725" },
            Card { id: "an_438", name: "A Bit Of Frustration", character: "An Shiraishi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/96/A_Bit_Of_Frustration.png/revision/latest/scale-to-width-down/800?cb=20220520071431" },
            Card { id: "toya_439", name: "Happy Birthday!!", character: "Toya Aoyagi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e2/Happy_Birthday%21%21_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20220524154301" },
            Card { id: "an_440", name: "Dressed In Pure White", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8b/Dressed_In_Pure_White_T.png/revision/latest/scale-to-width-down/800?cb=20220531030734" },
            Card { id: "shizuku_441", name: "Keeping You From Falling", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/63/Keeping_You_From_Falling_T.png/revision/latest/scale-to-width-down/800?cb=20220531030757" },
            Card { id: "meiko_442", name: "For All Your Hard Work", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/de/For_All_Your_Hard_Work_T.png/revision/latest/scale-to-width-down/800?cb=20220531030850" },
            Card { id: "airi_443", name: "Captivated by Cuteness", character: "Airi Momoi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/f/ff/Captivated_by_Cuteness_T.png/revision/latest/scale-to-width-down/800?cb=20251221110134" },
            Card { id: "kohane_444", name: "Pretty Bridesmaid", character: "Kohane Azusawa", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d1/Pretty_Bridesmaid.png/revision/latest/scale-to-width-down/800?cb=20220531072430" },
            Card { id: "mafuyu_445", name: "In The Warmth Of Glowing Dusk", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ac/In_The_Warmth_Of_Glowing_Dusk_T.png/revision/latest/scale-to-width-down/800?cb=20220610030352" },
            Card { id: "mizuki_446", name: "Don't Be Scared", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/73/Don%27t_Be_Scared_T.png/revision/latest/scale-to-width-down/800?cb=20220610030341" },
            Card { id: "len_447", name: "Shyly Greeting While Hiding", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/92/Shyly_Greeting_While_Hiding_T.png/revision/latest/scale-to-width-down/800?cb=20220610030331" },
            Card { id: "ena_448", name: "The Best Angle For The Perfect Pic", character: "Ena Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/8/88/The_Best_Angle_For_The_Perfect_Pic_T.png/revision/latest/scale-to-width-down/800?cb=20230816090442" },
            Card { id: "kanade_449", name: "To Not Let Go Of That Hand", character: "Kanade Yoisaki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/34/To_Not_Let_Go_Of_That_Hand.png/revision/latest/scale-to-width-down/800?cb=20220610072210" },
            Card { id: "nene_450", name: "Thank You For Playing With Us", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7c/Thank_You_For_Playing_With_Us_T.png/revision/latest/scale-to-width-down/800?cb=20220620030800" },
            Card { id: "tsukasa_451", name: "A Persistent Game Of Tag", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/44/A_Persistent_Game_Of_Tag_T.png/revision/latest/scale-to-width-down/800?cb=20220620030747" },
            Card { id: "emu_452", name: "Fishing Before The Storm", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/83/Fishing_Before_The_Storm_T.png/revision/latest/scale-to-width-down/800?cb=20220620030734" },
            Card { id: "meiko_453", name: "A Challenging Spirit!", character: "MEIKO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e9/A_Challenging_Spirit%21_T.png/revision/latest/scale-to-width-down/800?cb=20220620071031" },
            Card { id: "rui_454", name: "Survival Challenge!", character: "Rui Kamishiro", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/00/Survival_Challenge%21.png/revision/latest/scale-to-width-down/800?cb=20220620060613" },
            Card { id: "rui_455", name: "Happy Birthday!!", character: "Rui Kamishiro", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Happy_Birthday%21%21_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20220623170620" },
            Card { id: "honami_456", name: "The Courage I've Mustered", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/74/The_Courage_I%27ve_Mustered_T.png/revision/latest/scale-to-width-down/800?cb=20220630030507" },
            Card { id: "shiho_457", name: "The Right Path For Me", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0a/The_Right_Path_For_Me_T.png/revision/latest/scale-to-width-down/800?cb=20220630030719" },
            Card { id: "kanade_458", name: "With This Pitch...!", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b7/With_This_Pitch...%21_T.png/revision/latest/scale-to-width-down/800?cb=20220630031011" },
            Card { id: "minori_falling_honor", name: "Falling With Honor", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/63/Falling_With_Honor_T.png/revision/latest/scale-to-width-down/800?cb=20220630031857" },
            Card { id: "luka_460", name: "Support Under The Blazing Sun", character: "Megurine Luka", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1b/Support_Under_The_Blazing_Sun_T.png/revision/latest/scale-to-width-down/800?cb=20220630085946" },
            Card { id: "ena_460", name: "This Claw's Too Weak!", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6b/This_Claw%27s_Too_Weak%21_T.png/revision/latest/scale-to-width-down/800?cb=20220630031947" },
            Card { id: "ichika_462", name: "I Have To Act On My Own", character: "Ichika Hoshino", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/dc/I_Have_To_Act_On_My_Own.png/revision/latest/scale-to-width-down/800?cb=20220630085713" },
            Card { id: "an_463", name: "Gentle Memories", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/01/Gentle_Memories_T.png/revision/latest/scale-to-width-down/800?cb=20220711052010" },
            Card { id: "akito_464", name: "One-Act Morning Practice", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8e/One-Act_Morning_Practice_T.png/revision/latest/scale-to-width-down/800?cb=20220711052057" },
            Card { id: "rin_465", name: "Be Quiet During The Movie!", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Be_Quiet_During_The_Movie%21_T.png/revision/latest/scale-to-width-down/800?cb=20220711052144" },
            Card { id: "kohane_466", name: "Lemonade Break ♪", character: "Kohane Azusawa", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/59/Lemonade_Break_%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20220711051927" },
            Card { id: "toya_467", name: "What Happened To What I Felt", character: "Toya Aoyagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f5/What_Happened_To_What_I_Felt.png/revision/latest/scale-to-width-down/800?cb=20220711051849" },
            Card { id: "nene_468", name: "Happy Birthday!!", character: "Nene Kusanagi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9e/Happy_Birthday%21%21_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20220718170752" },
            Card { id: "saki_469", name: "Abyss Of Memories", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/df/Abyss_Of_Memories_T.png/revision/latest/scale-to-width-down/800?cb=20220721032339" },
            Card { id: "ichika_470", name: "Let Me Hear That Song", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/29/Let_Me_Hear_That_Song_T.png/revision/latest/scale-to-width-down/800?cb=20220721032339" },
            Card { id: "len_471", name: "A Moment After School", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d6/A_Moment_After_School_T.png/revision/latest/scale-to-width-down/800?cb=20220721032329" },
            Card { id: "kaito_472", name: "Facing Your Song", character: "KAITO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1f/Facing_Your_Song_T.png/revision/latest/scale-to-width-down/800?cb=20220721063641" },
            Card { id: "shiho_473", name: "Head-On Rematch", character: "Shiho Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/59/Head-On_Rematch.png/revision/latest/scale-to-width-down/800?cb=20220721063556" },
            Card { id: "an_474", name: "Happy Birthday!!", character: "An Shiraishi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2b/Happy_Birthday%21%21_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20220725173942" },
            Card { id: "nene_475", name: "I'm Not Losing My Target", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/91/I%27m_Not_Losing_My_Target_T.png/revision/latest/scale-to-width-down/800?cb=20220731030642" },
            Card { id: "emu_476", name: "Our Eyes Are Sparkling☆", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ae/Our_Eyes_Are_Sparkling%E2%98%86_T.png/revision/latest/scale-to-width-down/800?cb=20220731030742" },
            Card { id: "toya_477", name: "Popping Puyos At Lightspeed", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/57/Popping_Puyos_At_Lightspeed_T.png/revision/latest/scale-to-width-down/800?cb=20220731030823" },
            Card { id: "akito_478", name: "With The Plushies", character: "Akito Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/77/With_The_Plushies_T.png/revision/latest/scale-to-width-down/800?cb=20220731034119" },
            Card { id: "miku_479", name: "Miku Miku ☆ Gunner!", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f8/Miku_Miku_%E2%98%86_Gunner%21.png/revision/latest/scale-to-width-down/800?cb=20220731002455" },
            Card { id: "ichika_480", name: "Happy Birthday!!", character: "Ichika Hoshino", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/9/99/Happy_Birthday%21%21_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20260818062023" },
            Card { id: "airi_481", name: "The Strongest Idol Smile!", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/70/The_Strongest_Idol_Smile%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221110254" },
            Card { id: "shizuku_482", name: "Did It Fall Over?", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9c/Did_It_Fall_Over%3F_T.png/revision/latest/scale-to-width-down/800?cb=20220810030257" },
            Card { id: "meiko_483", name: "Let's Start With Some Sit-Ups", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f7/Let%27s_Start_With_Some_Sit-Ups_T.png/revision/latest/scale-to-width-down/800?cb=20220810030244" },
            Card { id: "minori_484", name: "Smoothies Blended With Feelings", character: "Minori Hanasato", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/62/Smoothies_Blended_With_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20220810070314" },
            Card { id: "haruka_485", name: "Summer! Training Camp! Swimsuit!", character: "Haruka Kiritani", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/00/Summer%21_Training_Camp%21_Swimsuit%21.png/revision/latest/scale-to-width-down/800?cb=20220810070231" },
            Card { id: "mizuki_486", name: "What Gave Me Courage", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/27/What_Gave_Me_Courage_T.png/revision/latest/scale-to-width-down/800?cb=20220820030238" },
            Card { id: "kanade_487", name: "Squinting At The Sunlight", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b8/Squinting_At_The_Sunlight_T.png/revision/latest/scale-to-width-down/800?cb=20220820030226" },
            Card { id: "mafuyu_488", name: "Distant Warmth", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/45/Distant_Warmth_T.png/revision/latest/scale-to-width-down/800?cb=20220820030215" },
            Card { id: "ena_489", name: "I Want To Make Something Good", character: "Ena Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/58/I_Want_To_Make_Something_Good_T.png/revision/latest/scale-to-width-down/800?cb=20220820060744" },
            Card { id: "luka_490", name: "Choosing To Wait", character: "Megurine Luka", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d8/Choosing_To_Wait.png/revision/latest/scale-to-width-down/800?cb=20220820060659" },
            Card { id: "mizuki_491", name: "Happy Birthday!!", character: "Mizuki Akiyama", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4d/Happy_Birthday%21%21_%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20220826202707" },
            Card { id: "miku_492", name: "Happy Anniversary!!", character: "Hatsune Miku", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1c/Happy_Anniversary%21%21_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20220830162054" },
            Card { id: "shiho_493", name: "An All-Out Performance", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f7/An_All-Out_Performance_T.png/revision/latest/scale-to-width-down/800?cb=20220831030241" },
            Card { id: "ichika_494", name: "Waiting For Inspiration", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5f/Waiting_For_Inspiration_T.png/revision/latest/scale-to-width-down/800?cb=20220831030227" },
            Card { id: "saki_495", name: "You're Really Buff Now?!", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2a/You%27re_Really_Buff_Now%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20220831030216" },
            Card { id: "rin_496", name: "Unspeakable Words", character: "Kagamine Rin", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/75/Unspeakable_Words_T.png/revision/latest/scale-to-width-down/800?cb=20220831082621" },
            Card { id: "honami_497", name: "The Strength To Believe", character: "Honami Mochizuki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c0/The_Strength_To_Believe.png/revision/latest/scale-to-width-down/800?cb=20220831082846" },
            Card { id: "emu_498", name: "Happy Birthday!!", character: "Emu Otori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Happy_Birthday%21%21_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20220908160410" },
            Card { id: "ena_499", name: "The Animal From My Memory", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5d/The_Animal_From_My_Memory_T.png/revision/latest/scale-to-width-down/800?cb=20220909031425" },
            Card { id: "honami_500", name: "How Did This Happen?", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b4/How_Did_This_Happen%3F_T.png/revision/latest/scale-to-width-down/800?cb=20220909031842" },
            Card { id: "emu_501", name: "The Same Face As Mr. Octopus☆", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c4/The_Same_Face_As_Mr._Octopus%E2%98%86_T.png/revision/latest/scale-to-width-down/800?cb=20220909031918" },
            Card { id: "len_502", name: "My Own Way Of Being Cool!", character: "Kagamine Len", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/ce/My_Own_Way_Of_Being_Cool%21_T.png/revision/latest/scale-to-width-down/800?cb=20220909131403" },
            Card { id: "kanade_503", name: "Guiding Encounters", character: "Kanade Yoisaki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9f/Guiding_Encounters.png/revision/latest/scale-to-width-down/800?cb=20220909131932" },
            Card { id: "toya_504", name: "From Now On, Always", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/87/From_Now_On%2C_Always_T.png/revision/latest/scale-to-width-down/800?cb=20220920031839" },
            Card { id: "kohane_505", name: "Midnight Making", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5a/Midnight_Making_T.png/revision/latest/scale-to-width-down/800?cb=20220920031937" },
            Card { id: "kaito_506", name: "It's About The Particulars, No?", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a1/It%27s_About_The_Particulars%2C_No%3F_T.png/revision/latest/scale-to-width-down/800?cb=20220920032100" },
            Card { id: "an_507", name: "Nuanced Language", character: "An Shiraishi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/65/Nuanced_Language_T.png/revision/latest/scale-to-width-down/800?cb=20220920032339" },
            Card { id: "akito_508", name: "How We Each Spend Our Days Off", character: "Akito Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3b/How_We_Each_Spend_Our_Days_Off.png/revision/latest/scale-to-width-down/800?cb=20220920032212" },
            Card { id: "miku_509", name: "At Least Let Me", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/31/At_Least_Let_Me_T.png/revision/latest/scale-to-width-down/800?cb=20220930030401" },
            Card { id: "luka_510", name: "Recounting To Your Feelings", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1f/Recounting_To_Your_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20220930030530" },
            Card { id: "mafuyu_511", name: "Gentle Magic Words", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5a/Gentle_Magic_Words_T.png/revision/latest/scale-to-width-down/800?cb=20220930030137" },
            Card { id: "shizuku_512", name: "Relaxing With Manjus♪", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/10/Relaxing_With_Manjus%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20220930030927" },
            Card { id: "akito_513", name: "Those Wild Cheers", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/db/Those_Wild_Cheers_T.png/revision/latest/scale-to-width-down/800?cb=20220930030116" },
            Card { id: "rui_514", name: "Words Of Encouragement", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5f/Words_Of_Encouragement_T.png/revision/latest/scale-to-width-down/800?cb=20220930030107" },
            Card { id: "honami_515", name: "Getting Our Name Out There", character: "Honami Mochizuki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b0/Getting_Our_Name_Out_There_T.png/revision/latest/scale-to-width-down/800?cb=20220930063800" },
            Card { id: "haruka_516", name: "Happy Birthday!! 2022", character: "Haruka Kiritani", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d3/Happy_Birthday%21%21_2022_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20221005123401" },
            Card { id: "minori_517", name: "Beyond The Spotlight", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/25/Beyond_The_Spotlight_T.png/revision/latest/scale-to-width-down/800?cb=20221012030033" },
            Card { id: "haruka_518", name: "Connect Even The Heart", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Connect_Even_The_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20221012030020" },
            Card { id: "airi_519", name: "Solo Show Strategy Meeting!", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/60/Solo_Show_Strategy_Meeting%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221110855" },
            Card { id: "shizuku_520", name: "Excited Unboxing♪", character: "Shizuku Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d6/Excited_Unboxing%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20221015193955" },
            Card { id: "kaito_521", name: "Mentors We Can Count On", character: "KAITO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/08/Mentors_We_Can_Count_On.png/revision/latest/scale-to-width-down/800?cb=20221126165834" },
            Card { id: "rui_522", name: "Blowing In The Evening Breeze", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Blowing_In_The_Evening_Breeze_T.png/revision/latest/scale-to-width-down/800?cb=20221021030124" },
            Card { id: "tsukasa_523", name: "A Rush Of Excitement", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/83/A_Rush_Of_Excitement_T.png/revision/latest/scale-to-width-down/800?cb=20221021030112" },
            Card { id: "nene_524", name: "A Childhood Friend's Gaze", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d3/A_Childhood_Friend%27s_Gaze_T.png/revision/latest/scale-to-width-down/800?cb=20221021030102" },
            Card { id: "miku_525", name: "Feeling Down, Down, Down", character: "Hatsune Miku", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e7/Feeling_Down%2C_Down%2C_Down_T.png/revision/latest/scale-to-width-down/800?cb=20221021071416" },
            Card { id: "emu_526", name: "Let's Do Some Improv♪", character: "Emu Otori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c3/Let%27s_Do_Some_Improv%E2%99%AA.png/revision/latest/scale-to-width-down/800?cb=20221021070622" },
            Card { id: "honami_527", name: "Happy Birthday!! 2022", character: "Honami Mochizuki", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/d/de/Happy_Birthday%21%21_2022_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20221026220744" },
            Card { id: "kohane_528", name: "I'll Protect You", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d2/I%27ll_Protect_You_T.png/revision/latest/scale-to-width-down/800?cb=20221031030307" },
            Card { id: "shiho_529", name: "Getting Closer At The School Festival", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f3/Getting_Closer_At_The_School_Festival_T.png/revision/latest/scale-to-width-down/800?cb=20221031030106" },
            Card { id: "minori_lose_my_head", name: "I'm Gonna Lose My Head!", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/I%27m_Gonna_Lose_My_Head%21_T.png/revision/latest/scale-to-width-down/800?cb=20221031030101" },
            Card { id: "haruka_531", name: "Drowning In Dazzlement", character: "Haruka Kiritani", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6f/Drowning_In_Dazzlement_T.png/revision/latest/scale-to-width-down/800?cb=20230814095625" },
            Card { id: "rin_532", name: "Let's Enjoy The School Festival♪", character: "Kagamine Rin", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4b/Let%27s_Enjoy_The_School_Festival%E2%99%AA.png/revision/latest/scale-to-width-down/800?cb=20221031062713" },
            Card { id: "meiko_533", name: "Happy Anniversary!! 2022", character: "MEIKO", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/b/be/Happy_Anniversary%21%21_2022_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20221104192011" },
            Card { id: "akito_534", name: "Happy Birthday!! 2022", character: "Akito Shinonome", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3e/Happy_Birthday%21%21_2022_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20221111152749" },
            Card { id: "ichika_535", name: "Connecting Tones", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/86/Connecting_Tones_T.png/revision/latest/scale-to-width-down/800?cb=20221111031334" },
            Card { id: "miku_537", name: "Voices In Unison", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/40/Voices_In_Unison_T.png/revision/latest/scale-to-width-down/800?cb=20221111031404" },
            Card { id: "saki_538", name: "Kindness I Can Lean On", character: "Saki Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3f/Kindness_I_Can_Lean_On_T.png/revision/latest/scale-to-width-down/800?cb=20221111173734" },
            Card { id: "kaito_539", name: "Strumming Supporter", character: "KAITO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6e/Strumming_Supporter.png/revision/latest/scale-to-width-down/800?cb=20221111173753" },
            Card { id: "ena_540", name: "I Want To Capture That Expression", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e5/I_Want_To_Capture_That_Expression_T.png/revision/latest/scale-to-width-down/800?cb=20221120030109" },
            Card { id: "kanade_541", name: "The Best Specialty Shop In Town", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/51/The_Best_Specialty_Shop_In_Town_T.png/revision/latest/scale-to-width-down/800?cb=20221120030045" },
            Card { id: "mafuyu_542", name: "A Somewhat Different Dinner Table", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b4/A_Somewhat_Different_Dinner_Table_T.png/revision/latest/scale-to-width-down/800?cb=20221120030056" },
            Card { id: "mizuki_543", name: "I'll Go Ask Li'l Bro Too!", character: "Mizuki Akiyama", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7d/I%27ll_Go_Ask_Li%27l_Bro_Too%21_T.png/revision/latest/scale-to-width-down/800?cb=20221120124345" },
            Card { id: "len_544", name: "Ways To Get Involved", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/33/Ways_To_Get_Involved.png/revision/latest/scale-to-width-down/800?cb=20221120113637" },
            Card { id: "haruka_545", name: "The World's Best Smile", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/56/The_World%27s_Best_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20221130030034" },
            Card { id: "airi_546", name: "Many Feelings Delivered", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/48/Many_Feelings_Delivered_T.png/revision/latest/scale-to-width-down/800?cb=20251221111039" },
            Card { id: "honami_546", name: "With A Side Of Compassion", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a5/With_A_Side_Of_Compassion_T.png/revision/latest/scale-to-width-down/800?cb=20221111031416" },
            Card { id: "meiko_547", name: "As A Fan", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/84/As_A_Fan_T.png/revision/latest/scale-to-width-down/800?cb=20221130030007" },
            Card { id: "minori_548", name: "Late-Night MC Training", character: "Minori Hanasato", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d1/Late-Night_MC_Training_T.png/revision/latest/scale-to-width-down/800?cb=20221130065626" },
            Card { id: "shizuku_549", name: "Focusing On What Lies Ahead", character: "Shizuku Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4f/Focusing_On_What_Lies_Ahead.png/revision/latest/scale-to-width-down/800?cb=20221130070038" },
            Card { id: "shizuku_550", name: "Happy Birthday!! 2022", character: "Shizuku Hinomori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b5/Happy_Birthday%21%21_2022_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20221205151400" },
            Card { id: "akito_551", name: "The Reason For His Words", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cb/The_Reason_For_His_Words_T.png/revision/latest/scale-to-width-down/800?cb=20221211030052" },
            Card { id: "toya_552", name: "Christmas At The Aoyagis'", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Christmas_At_The_Aoyagis%27_T.png/revision/latest/scale-to-width-down/800?cb=20221211030036" },
            Card { id: "luka_553", name: "Hurry To Your Teammate!", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/47/Hurry_To_Your_Teammate%21_T.png/revision/latest/scale-to-width-down/800?cb=20221211030020" },
            Card { id: "kohane_554", name: "Countdown to Christmas!", character: "Kohane Azusawa", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6a/Countdown_to_Christmas%21_T.png/revision/latest/scale-to-width-down/800?cb=20221211060819" },
            Card { id: "an_555", name: "Limited Menu Survey!", character: "An Shiraishi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/47/Limited_Menu_Survey%21.png/revision/latest/scale-to-width-down/800?cb=20221211061131" },
            Card { id: "shizuku_556", name: "Make Every Shot Count", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fb/Make_Every_Shot_Count_T.png/revision/latest/scale-to-width-down/800?cb=20221221030017" },
            Card { id: "mafuyu_557", name: "A Stillness Only You Know", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d8/A_Stillness_Only_You_Know_T.png/revision/latest/scale-to-width-down/800?cb=20221221030009" },
            Card { id: "kaito_558", name: "What Style Would Be Good?", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7b/What_Style_Would_Be_Good%3F_T.png/revision/latest/scale-to-width-down/800?cb=20221221031700" },
            Card { id: "airi_559", name: "Intro To Tea Ceremony", character: "Airi Momoi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9a/Intro_To_Tea_Ceremony_T.png/revision/latest/scale-to-width-down/800?cb=20251221111201" },
            Card { id: "shiho_560", name: "Leo/need Have Fun In The Snow", character: "Shiho Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8e/Leo-need_Have_Fun_In_The_Snow.png/revision/latest/scale-to-width-down/800?cb=20221221075737" },
            Card { id: "rin_561", name: "Happy Anniversary!! 2022", character: "Kagamine Rin", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2b/Happy_Anniversary%21%21_2022_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20221226161601" },
            Card { id: "len_562", name: "Happy Anniversary!! 2022", character: "Kagamine Len", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/3/33/Happy_Anniversary%21%21_2022_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20221226161049" },
            Card { id: "ena_563", name: "Regretful Pentimento", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/64/Regretful_Pentimento_T.png/revision/latest/scale-to-width-down/800?cb=20221231030022" },
            Card { id: "mizuki_564", name: "Solitude Utopia", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c0/Solitude_Utopia_T.png/revision/latest/scale-to-width-down/800?cb=20221231030010" },
            Card { id: "tsukasa_565", name: "Man Of Festivity", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/76/Man_Of_Festivity_T.png/revision/latest/scale-to-width-down/800?cb=20221231030102" },
            Card { id: "an_566", name: "Light Up The Slopes", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/db/Light_Up_The_Slopes_T.png/revision/latest/scale-to-width-down/800?cb=20221231030049" },
            Card { id: "rin_567", name: "Playing Tag With Lion Dance Robot", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/ff/Playing_Tag_With_Lion_Dance_Robot_T.png/revision/latest/scale-to-width-down/800?cb=20221231030033" },
            Card { id: "nene_568", name: "Drive GO! GO!", character: "Nene Kusanagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f9/Drive_GO%21_GO%21_T.png/revision/latest/scale-to-width-down/800?cb=20221231071349" },
            Card { id: "akito_569", name: "It's About The Journey", character: "Akito Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/54/It%27s_About_The_Journey.png/revision/latest/scale-to-width-down/800?cb=20221231071402" },
            Card { id: "shiho_570", name: "Happy Birthday!! 2023", character: "Shiho Hinomori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/Happy_Birthday%21%21_2023_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20230107185833" },
            Card { id: "emu_571", name: "The Sparkle In Your Eyes", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ef/The_Sparkle_In_Your_Eyes_T.png/revision/latest/scale-to-width-down/800?cb=20230110030227" },
            Card { id: "rui_572", name: "I Can't Just Lose, Can I?", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2c/I_Can%27t_Just_Lose%2C_Can_I%3F_T.png/revision/latest/scale-to-width-down/800?cb=20230110030111" },
            Card { id: "len_573", name: "A Treasure Chest Of Fun", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/82/A_Treasure_Chest_Of_Fun_T.png/revision/latest/scale-to-width-down/800?cb=20230110030052" },
            Card { id: "tsukasa_574", name: "Never Give Up", character: "Tsukasa Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/3/34/Never_Give_Up_T.png/revision/latest/scale-to-width-down/800?cb=20230110063055" },
            Card { id: "nene_575", name: "Lessons Learnt Alone", character: "Nene Kusanagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a4/Lessons_Learnt_Alone.png/revision/latest/scale-to-width-down/800?cb=20230110062954" },
            Card { id: "honami_576", name: "Aftermath Of Courage", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/52/Aftermath_Of_Courage_T.png/revision/latest/scale-to-width-down/800?cb=20230121034127" },
            Card { id: "saki_577", name: "Dozing Off In Art Class", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/db/Dozing_Off_In_Art_Class_T.png/revision/latest/scale-to-width-down/800?cb=20230121034125" },
            Card { id: "shiho_578", name: "Important Preparations", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/25/Important_Preparations_T.png/revision/latest/scale-to-width-down/800?cb=20230121034124" },
            Card { id: "miku_579", name: "Watchful Seniors", character: "Hatsune Miku", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/74/Watchful_Seniors_T.png/revision/latest/scale-to-width-down/800?cb=20230121080734" },
            Card { id: "ichika_580", name: "Nervous Message Of Thanks", character: "Ichika Hoshino", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1f/Nervous_Message_Of_Thanks.png/revision/latest/scale-to-width-down/800?cb=20230121082713" },
            Card { id: "mafuyu_581", name: "Happy Birthday!! 2023", character: "Mafuyu Asahina", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/9/98/Happy_Birthday%21%21_2023_%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20230127000625" },
            Card { id: "luka_582", name: "Happy Anniversary!! 2023", character: "Megurine Luka", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/3/33/Happy_Anniversary%21%21_2023_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20230129160307" },
            Card { id: "ichika_583", name: "Warmth In The Dim Light", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/75/Warmth_In_The_Dim_Light_T.png/revision/latest/scale-to-width-down/800?cb=20230131030341" },
            Card { id: "nene_584", name: "Hold Them In Your Mind", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bf/Hold_Them_In_Your_Mind_T.png/revision/latest/scale-to-width-down/800?cb=20230131030331" },
            Card { id: "kanade_585", name: "Thinking Of Who It's For", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b8/Thinking_Of_Who_It%27s_For_T.png/revision/latest/scale-to-width-down/800?cb=20230131030320" },
            Card { id: "honami_586", name: "Beyond A Smile", character: "Honami Mochizuki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cf/Beyond_A_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20230131181355" },
            Card { id: "len_587", name: "Gifts Give Form To Feelings", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ed/Gifts_Give_Form_To_Feelings.png/revision/latest/scale-to-width-down/800?cb=20230131181106" },
            Card { id: "kanade_588", name: "Happy Birthday!! 2023", character: "Kanade Yoisaki", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/a/aa/Happy_Birthday%21%21_2023_%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20230209151540" },
            Card { id: "shizuku_589", name: "Graduating To Independence", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/22/Graduating_To_Independence_T.png/revision/latest/scale-to-width-down/800?cb=20230210030243" },
            Card { id: "minori_590", name: "Nom Nom Time!", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/84/Nom_Nom_Time%21_T.png/revision/latest/scale-to-width-down/800?cb=20230210030232" },
            Card { id: "airi_591", name: "Don't Push Yourself", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2e/Don%27t_Push_Yourself_T.png/revision/latest/scale-to-width-down/800?cb=20251221111310" },
            Card { id: "haruka_592", name: "This Place I've Returned To", character: "Haruka Kiritani", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c8/This_Place_I%27ve_Returned_To_T.png/revision/latest/scale-to-width-down/800?cb=20230210082557" },
            Card { id: "meiko_593", name: "To Be More And More Supportive", character: "MEIKO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/05/To_Be_More_And_More_Supportive.png/revision/latest/scale-to-width-down/800?cb=20230210082630" },
            Card { id: "kaito_594", name: "Happy Anniversary!! 2023", character: "KAITO", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/0/06/Happy_Anniversary%21%21_2023_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20230216170149" },
            Card { id: "kohane_595", name: "After The Climax", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/94/After_The_Climax_T.png/revision/latest/scale-to-width-down/800?cb=20230219033012" },
            Card { id: "an_596", name: "Look Up To An Incredible Sight", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/52/Look_Up_To_An_Incredible_Sight_T.png/revision/latest/scale-to-width-down/800?cb=20230219033012" },
            Card { id: "akito_597", name: "Strategy Meeting With Cheesecake", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ad/Strategy_Meeting_With_Cheesecake_T.png/revision/latest/scale-to-width-down/800?cb=20230219033011" },
            Card { id: "toya_598", name: "Perfect Librarian", character: "Toya Aoyagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/3/37/Perfect_Librarian_T.png/revision/latest/scale-to-width-down/800?cb=20230219065358" },
            Card { id: "luka_599", name: "Resonating Roughly But Richly", character: "Megurine Luka", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5c/Resonating_Roughly_But_Richly.png/revision/latest/scale-to-width-down/800?cb=20230219064953" },
            Card { id: "toya_600", name: "Amid Unchanging Warmth", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/dc/Amid_Unchanging_Warmth_T.png/revision/latest/scale-to-width-down/800?cb=20230228030901" },
            Card { id: "rui_601", name: "A Sudden Trial", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3b/A_Sudden_Trial_T.png/revision/latest/scale-to-width-down/800?cb=20230228032125" },
            Card { id: "kaito_602", name: "It's All In The Mixing!", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b9/It%27s_All_In_The_Mixing%21_T.png/revision/latest/scale-to-width-down/800?cb=20230228031622" },
            Card { id: "miku_603", name: "Good At Cooking?", character: "Hatsune Miku", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/13/Good_At_Cooking%3F_T.png/revision/latest/scale-to-width-down/800?cb=20230228115121" },
            Card { id: "saki_604", name: "Simmered Gently and Lovingly", character: "Saki Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/64/Simmered_Gently_and_Lovingly.png/revision/latest/scale-to-width-down/800?cb=20230228114236" },
            Card { id: "kohane_605", name: "Happy Birthday!! 2023", character: "Kohane Azusawa", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/0/03/Happy_Birthday%21%21_2023_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20230301153920" },
            Card { id: "tsukasa_606", name: "In Tearful Eyes, An Immortal Bird", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d9/In_Tearful_Eyes%2C_An_Immortal_Bird_T.png/revision/latest/scale-to-width-down/800?cb=20230311030042" },
            Card { id: "emu_607", name: "Quack ☆ A Ducky Endeavor!", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/12/Quack_%E2%98%86_A_Ducky_Endeavor%21_T.png/revision/latest/scale-to-width-down/800?cb=20230311030027" },
            Card { id: "nene_608", name: "The Gap Is Laid Bare", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d6/The_Gap_Is_Laid_Bare_T.png/revision/latest/scale-to-width-down/800?cb=20230311030014" },
            Card { id: "rui_609", name: "Secret Weapon: Robo-Phoenix!", character: "Rui Kamishiro", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d1/Secret_Weapon_-_Robo-Phoenix%21_T.png/revision/latest/scale-to-width-down/800?cb=20230311070457" },
            Card { id: "meiko_610", name: "Strength From Kindness", character: "MEIKO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6d/Strength_From_Kindness.png/revision/latest/scale-to-width-down/800?cb=20230311065910" },
            Card { id: "airi_611", name: "Happy Birthday!! 2023", character: "Airi Momoi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/2/27/Happy_Birthday%21%21_2023_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20251221111401" },
            Card { id: "kanade_612", name: "Burning Resolve", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9e/Burning_Resolve_T.png/revision/latest/scale-to-width-down/800?cb=20230321030025" },
            Card { id: "ena_613", name: "Peaceful Moments, If Nothing Else", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/dd/Peaceful_Moments%2C_If_Nothing_Else_T.png/revision/latest/scale-to-width-down/800?cb=20230321030012" },
            Card { id: "mizuki_614", name: "Retail Therapy", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ec/Retail_Therapy_T.png/revision/latest/scale-to-width-down/800?cb=20230321210307" },
            Card { id: "kaito_615", name: "Fury Incarnate", character: "KAITO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/2/21/Fury_Incarnate_T.png/revision/latest/scale-to-width-down/800?cb=20230321070509" },
            Card { id: "mafuyu_616", name: "Unstoppable Feelings", character: "Mafuyu Asahina", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/39/Unstoppable_Feelings.png/revision/latest/scale-to-width-down/800?cb=20230321070817" },
            Card { id: "rin_617", name: "A Bridge To Mend Your Bond", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1e/A_Bridge_To_Mend_Your_Bond_T.png/revision/latest/scale-to-width-down/800?cb=20230330043713" },
            Card { id: "len_618", name: "My Cheer For You", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5f/My_Cheer_For_You_T.png/revision/latest/scale-to-width-down/800?cb=20230330043732" },
            Card { id: "shiho_619", name: "Our Sounds Combined", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/60/Our_Sounds_Combined_T.png/revision/latest/scale-to-width-down/800?cb=20230330044502" },
            Card { id: "an_620", name: "Meeting On An Errand", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ea/Meeting_On_An_Errand_T.png/revision/latest/scale-to-width-down/800?cb=20230330045327" },
            Card { id: "ena_621", name: "Turn Feelings Into Art", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d6/Turn_Feelings_Into_Art_T.png/revision/latest/scale-to-width-down/800?cb=20230330045703" },
            Card { id: "miku_622", name: "Intro To Street Music", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/16/Intro_To_Street_Music_T.png/revision/latest/scale-to-width-down/800?cb=20230330050940" },
            Card { id: "nene_623", name: "To Become The Canary", character: "Nene Kusanagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/8/89/To_Become_The_Canary_T.png/revision/latest/scale-to-width-down/800?cb=20230330072203" },
            Card { id: "saki_624", name: "Ready To Take It All On", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/45/Ready_To_Take_It_All_On_T.png/revision/latest/scale-to-width-down/800?cb=20230411030030" },
            Card { id: "honami_625", name: "Just Get Over This Feeling", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2e/Just_Get_Over_This_Feeling_T.png/revision/latest/scale-to-width-down/800?cb=20230411030020" },
            Card { id: "meiko_626", name: "Dependable Warmth", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/32/Dependable_Warmth_T.png/revision/latest/scale-to-width-down/800?cb=20230411030011" },
            Card { id: "ichika_627", name: "An Awaited Message", character: "Ichika Hoshino", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6e/An_Awaited_Message_T.png/revision/latest/scale-to-width-down/800?cb=20230411070411" },
            Card { id: "shiho_628", name: "Technical Expert", character: "Shiho Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/56/Technical_Expert.png/revision/latest/scale-to-width-down/800?cb=20230411070510" },
            Card { id: "minori_629", name: "Happy Birthday!! 2023", character: "Minori Hanasato", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7d/Happy_Birthday%21%21_2023_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20230415090351" },
            Card { id: "airi_630", name: "Growing Distance", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/de/Growing_Distance_T.png/revision/latest/scale-to-width-down/800?cb=20251221111515" },
            Card { id: "haruka_631", name: "Things May Change", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0b/Things_May_Change_T.png/revision/latest/scale-to-width-down/800?cb=20230421030045" },
            Card { id: "shizuku_632", name: "Energetic On Location!", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f1/Energetic_On_Location%21_T.png/revision/latest/scale-to-width-down/800?cb=20230421030034" },
            Card { id: "kaito_633", name: "Faith In Unfading Feelings", character: "KAITO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Faith_In_Unfading_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20230421135226" },
            Card { id: "minori_634", name: "Soothed By Friendship", character: "Minori Hanasato", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d3/Soothed_By_Friendship.png/revision/latest/scale-to-width-down/800?cb=20230421135045" },
            Card { id: "ena_635", name: "Happy Birthday!! 2023", character: "Ena Shinonome", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cf/Happy_Birthday%21%21_2023_%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20230430012121" },
            Card { id: "mizuki_636", name: "What I've Learned", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1c/What_I%27ve_Learned_T.png/revision/latest/scale-to-width-down/800?cb=20230430030046" },
            Card { id: "mafuyu_637", name: "Walls Closing In", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5e/Walls_Closing_In_T.png/revision/latest/scale-to-width-down/800?cb=20230430030034" },
            Card { id: "luka_638", name: "Take A New Angle", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7f/Take_A_New_Angle_T.png/revision/latest/scale-to-width-down/800?cb=20230430030023" },
            Card { id: "len_639", name: "Kindness In A Ribbon", character: "Kagamine Len", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1e/Kindness_In_A_Ribbon_T.png/revision/latest/scale-to-width-down/800?cb=20231122205048" },
            Card { id: "ena_640", name: "Frustration, Regret and Gratitude", character: "Ena Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f5/Frustration%2C_Regret_and_Gratitude.png/revision/latest/scale-to-width-down/800?cb=20230819021012" },
            Card { id: "saki_641", name: "Happy Birthday!! 2023", character: "Saki Tenma", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/8/81/Happy_Birthday%21%21_2023_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20230509103736" },
            Card { id: "haruka_642", name: "Donuts And Memories", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c0/Donuts_And_Memories_T.png/revision/latest/scale-to-width-down/800?cb=20230516103435" },
            Card { id: "ichika_643", name: "Escape By Sea", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/47/Escape_By_Sea_T.png/revision/latest/scale-to-width-down/800?cb=20230511142030" },
            Card { id: "miku_644", name: "Yokohama? I Predict Good Food♪", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/68/Yokohama%3F_I_Predict_Good_Food%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20230511100010" },
            Card { id: "saki_645", name: "Feeling Like An Incognito Idol", character: "Saki Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/9/97/Feeling_Like_An_Incognito_Idol_T.png/revision/latest/scale-to-width-down/800?cb=20230515163644" },
            Card { id: "nene_646", name: "Gentle Encouragement From Afar", character: "Nene Kusanagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/2/22/Gentle_Encouragement_From_Afar.png/revision/latest/scale-to-width-down/800?cb=20230511100041" },
            Card { id: "tsukasa_647", name: "Happy Birthday!! 2023", character: "Tsukasa Tenma", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/7/77/Happy_Birthday%21%21_2023_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20230516230730" },
            Card { id: "nene_648", name: "Because I'm Not Enough", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/70/Because_I%27m_Not_Enough_T.png/revision/latest/scale-to-width-down/800?cb=20230520030110" },
            Card { id: "rui_649", name: "You Can Always Come To Us", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4e/You_Can_Always_Come_To_Us_T.png/revision/latest/scale-to-width-down/800?cb=20230520030047" },
            Card { id: "kaito_650", name: "Trust In Your Acts Of Support", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d1/Trust_In_Your_Acts_Of_Support_T.png/revision/latest/scale-to-width-down/800?cb=20230520030028" },
            Card { id: "emu_651", name: "After A Dream", character: "Emu Otori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9f/After_A_Dream_T.png/revision/latest/scale-to-width-down/800?cb=20230520134042" },
            Card { id: "tsukasa_652", name: "One Foot In Front Of The Other", character: "Tsukasa Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/48/One_Foot_In_Front_Of_The_Other.png/revision/latest/scale-to-width-down/800?cb=20230520193018" },
            Card { id: "toya_653", name: "Happy Birthday!! 2023", character: "Toya Aoyagi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Happy_Birthday%21%21_2023_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20230524234326" },
            Card { id: "honami_654", name: "A Bell Of Gratitude And Blessing", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d4/A_Bell_Of_Gratitude_And_Blessing_T.png/revision/latest/scale-to-width-down/800?cb=20230531030053" },
            Card { id: "emu_655", name: "Enter Count Otori!", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/84/Enter_Count_Otori%21_T.png/revision/latest/scale-to-width-down/800?cb=20230531030017" },
            Card { id: "kanade_656", name: "She Who Brings Me Warmth", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a2/She_Who_Brings_Me_Warmth_T.png/revision/latest/scale-to-width-down/800?cb=20230531030036" },
            Card { id: "rin_657", name: "Mission Accomplished! High Five!", character: "Kagamine Rin", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/9/90/Mission_Accomplished%21_High_Five%21_T.png/revision/latest/scale-to-width-down/800?cb=20230531125512" },
            Card { id: "mizuki_658", name: "Putting A Name To The Face", character: "Mizuki Akiyama", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/19/Putting_A_Name_To_The_Face.png/revision/latest/scale-to-width-down/800?cb=20230531104120" },
            Card { id: "an_659", name: "When The Floodgates Open", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a5/When_The_Floodgates_Open_T.png/revision/latest/scale-to-width-down/800?cb=20230610030053" },
            Card { id: "toya_660", name: "Understanding The Gap", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/54/Understanding_The_Gap_T.png/revision/latest/scale-to-width-down/800?cb=20230610030039" },
            Card { id: "rin_661", name: "Leave It To Us!", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e7/Leave_It_To_Us%21_T.png/revision/latest/scale-to-width-down/800?cb=20230610030024" },
            Card { id: "akito_662", name: "No Way Out In Sight", character: "Akito Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ef/No_Way_Out_In_Sight_T.png/revision/latest/scale-to-width-down/800?cb=20230610075617" },
            Card { id: "kohane_663", name: "Our Last Practice", character: "Kohane Azusawa", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/45/Our_Last_Practice.png/revision/latest/scale-to-width-down/800?cb=20230610075733" },
            Card { id: "minori_664", name: "I'll Treasure It For Life!", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cd/I%27ll_Treasure_It_For_Life%21_T.png/revision/latest/scale-to-width-down/800?cb=20230620030036" },
            Card { id: "airi_665", name: "For A Bigger, Better Stream", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b7/For_A_Bigger%2C_Better_Stream_T.png/revision/latest/scale-to-width-down/800?cb=20251221111640" },
            Card { id: "len_666", name: "We Would Know", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/31/We_Would_Know_T.png/revision/latest/scale-to-width-down/800?cb=20230620030010" },
            Card { id: "shizuku_667", name: "Lunch Break Study Session", character: "Shizuku Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0a/Lunch_Break_Study_Session_T.png/revision/latest/scale-to-width-down/800?cb=20230620093909" },
            Card { id: "haruka_668", name: "Behind The Surprise", character: "Haruka Kiritani", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cb/Behind_The_Surprise.png/revision/latest/scale-to-width-down/800?cb=20230620093944" },
            Card { id: "rui_669", name: "Happy Birthday!! 2023", character: "Rui Kamishiro", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/1/19/Happy_Birthday%21%21_2023_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20230624094936" },
            Card { id: "kohane_670", name: "Kaleidoscopic Steps", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c4/Kaleidoscopic_Steps_T.png/revision/latest/scale-to-width-down/800?cb=20230630030028" },
            Card { id: "akito_671", name: "Thirsting Wanderer", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/52/Thirsting_Wanderer_T.png/revision/latest/scale-to-width-down/800?cb=20230630030014" },
            Card { id: "rui_672", name: "Sentimental Snapshot", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cf/Sentimental_Snapshot_T.png/revision/latest/scale-to-width-down/800?cb=20230630030110" },
            Card { id: "shizuku_673", name: "Unseasonable Snowfall", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/ca/Unseasonable_Snowfall_T.png/revision/latest/scale-to-width-down/800?cb=20230630030057" },
            Card { id: "tsukasa_674", name: "Let's Settle This Now!", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3c/Let%27s_Settle_This_Now%21_T.png/revision/latest/scale-to-width-down/800?cb=20230630030044" },
            Card { id: "mafuyu_675", name: "A Time Of Rest", character: "Mafuyu Asahina", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/04/A_Time_Of_Rest_T.png/revision/latest/scale-to-width-down/800?cb=20230630070514" },
            Card { id: "airi_676", name: "I'm Excited Too", character: "Airi Momoi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4a/I%27m_Excited_Too.png/revision/latest/scale-to-width-down/800?cb=20251221111716" },
            Card { id: "mafuyu_677", name: "How I Really Feel", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/19/How_I_Really_Feel_T.png/revision/latest/scale-to-width-down/800?cb=20230711030040" },
            Card { id: "kanade_678", name: "I'm Here, My Friend", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/12/I%27m_Here%2C_My_Friend_T.png/revision/latest/scale-to-width-down/800?cb=20230711030020" },
            Card { id: "ena_679", name: "A Shadow Out Of Sight", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/62/A_Shadow_Out_Of_Sight_T.png/revision/latest/scale-to-width-down/800?cb=20230711030009" },
            Card { id: "mizuki_680", name: "An Awaited Notification", character: "Mizuki Akiyama", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4c/An_Awaited_Notification_T.png/revision/latest/scale-to-width-down/800?cb=20230711071016" },
            Card { id: "luka_681", name: "Growing Unease", character: "Megurine Luka", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/30/Growing_Unease.png/revision/latest/scale-to-width-down/800?cb=20230711070926" },
            Card { id: "nene_682", name: "Happy Birthday!! 2023", character: "Nene Kusanagi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/1/15/Happy_Birthday%21%21_2023_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20230719162038" },
            Card { id: "ichika_683", name: "The Vow In My Heart", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2b/The_Vow_In_My_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20230721030035" },
            Card { id: "shiho_684", name: "Because Today Is Special", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/03/Because_Today_Is_Special_T.png/revision/latest/scale-to-width-down/800?cb=20230721030022" },
            Card { id: "kaito_685", name: "Their Journey That I've Watched", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Their_Journey_That_I%27ve_Watched_T.png/revision/latest/scale-to-width-down/800?cb=20230721030008" },
            Card { id: "honami_686", name: "With All Our Supporters", character: "Honami Mochizuki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5c/With_All_Our_Supporters_T.png/revision/latest/scale-to-width-down/800?cb=20230721145536" },
            Card { id: "saki_687", name: "See You At The Thank You Show!", character: "Saki Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ed/See_You_At_The_Thank_You_Show%21.png/revision/latest/scale-to-width-down/800?cb=20230721160116" },
            Card { id: "an_688", name: "Happy Birthday!! 2023", character: "An Shiraishi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Happy_Birthday%21%21_2023_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20230726102619" },
            Card { id: "airi_689", name: "Happy Snacker!", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0b/Happy_Snacker%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221111825" },
            Card { id: "saki_690", name: "Peeking Around The Partition", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cc/Peeking_Around_The_Partition_T.png/revision/latest/scale-to-width-down/800?cb=20230731030106" },
            Card { id: "mizuki_691", name: "Perfect Presentation!", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/27/Perfect_Presentation%21_T.png/revision/latest/scale-to-width-down/800?cb=20230731030022" },
            Card { id: "minori_692", name: "Synonyms For Tasty", character: "Minori Hanasato", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/b/ba/Synonyms_For_Tasty_T.png/revision/latest/scale-to-width-down/800?cb=20230731063859" },
            Card { id: "emu_693", name: "A Day Out With Sis☆", character: "Emu Otori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/51/A_Day_Out_With_Sis%E2%98%86.png/revision/latest/scale-to-width-down/800?cb=20230731063154" },
            Card { id: "kohane_694", name: "In My Own Words", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9f/In_My_Own_Words_T.png/revision/latest/scale-to-width-down/800?cb=20230810030204" },
            Card { id: "akito_695", name: "Outfit Assembler!", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9e/Outfit_Assembler%21_T.png/revision/latest/scale-to-width-down/800?cb=20230810030133" },
            Card { id: "toya_696", name: "It's Been A While", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/73/It%27s_Been_A_While_T.png/revision/latest/scale-to-width-down/800?cb=20230810030101" },
            Card { id: "an_697", name: "Once In A While", character: "An Shiraishi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/67/Once_In_A_While_T.png/revision/latest/scale-to-width-down/800?cb=20230810145558" },
            Card { id: "miku_698", name: "Because You Burn So Bright", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c1/Because_You_Burn_So_Bright.png/revision/latest/scale-to-width-down/800?cb=20230810101218" },
            Card { id: "ichika_699", name: "Happy Birthday!! 2023", character: "Ichika Hoshino", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f6/Happy_Birthday%21%21_2023_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20260818211728" },
            Card { id: "emu_700", name: "A World Of Smiles", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/ba/A_World_Of_Smiles_T.png/revision/latest/scale-to-width-down/800?cb=20230821030051" },
            Card { id: "nene_701", name: "Everything, Even Sorrow", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/ce/Everything%2C_Even_Sorrow_T.png/revision/latest/scale-to-width-down/800?cb=20230821030032" },
            Card { id: "meiko_702", name: "Narrator Of Happiness", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/39/Narrator_Of_Happiness_T.png/revision/latest/scale-to-width-down/800?cb=20230821030015" },
            Card { id: "rui_703", name: "Troubled At Midnight", character: "Rui Kamishiro", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ad/Troubled_At_Midnight_T.png/revision/latest/scale-to-width-down/800?cb=20230821081431" },
            Card { id: "tsukasa_704", name: "Words Of Thanks", character: "Tsukasa Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/89/Words_Of_Thanks.png/revision/latest/scale-to-width-down/800?cb=20230821081029" },
            Card { id: "mizuki_705", name: "Happy Birthday!! 2023", character: "Mizuki Akiyama", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c3/Happy_Birthday%21%21_2023_%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20230826182046" },
            Card { id: "miku_706", name: "Happy Anniversary!! 2023", character: "Hatsune Miku", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/6/64/Happy_Anniversary%21%21_2023_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20231110231458" },
            Card { id: "miku_707", name: "Shiny Smiley Magic", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bc/Shiny_Smiley_Magic_T.png/revision/latest/scale-to-width-down/800?cb=20230831044705" },
            Card { id: "rin_708", name: "Another Me", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e2/Another_Me_T.png/revision/latest/scale-to-width-down/800?cb=20230831044703" },
            Card { id: "len_709", name: "Heartfelt Performance", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0f/Heartfelt_Performance_T.png/revision/latest/scale-to-width-down/800?cb=20260409074901" },
            Card { id: "luka_710", name: "Sharing My Shine", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/32/Sharing_My_Shine_T.png/revision/latest/scale-to-width-down/800?cb=20230831044659" },
            Card { id: "meiko_711", name: "Even Just A Little", character: "MEIKO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/4/43/Even_Just_A_Little_T.png/revision/latest/scale-to-width-down/800?cb=20230831061758" },
            Card { id: "kaito_712", name: "Ulterior Motive", character: "KAITO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5a/Ulterior_Motive.png/revision/latest/scale-to-width-down/800?cb=20230831061358" },
            Card { id: "emu_713", name: "Happy Birthday!! 2023", character: "Emu Otori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e2/Happy_Birthday%21%21_2023_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20230908193329" },
            Card { id: "saki_714", name: "Embracing Memories", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/77/Embracing_Memories_T.png/revision/latest/scale-to-width-down/800?cb=20230911033539" },
            Card { id: "shiho_715", name: "Can't Beat That Stare", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/68/Can%27t_Beat_That_Stare_T.png/revision/latest/scale-to-width-down/800?cb=20230911033538" },
            Card { id: "haruka_716", name: "Unbeatable Coordination!", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/63/Unbeatable_Coordination%21_T.png/revision/latest/scale-to-width-down/800?cb=20230911033534" },
            Card { id: "emu_717", name: "A Sweet, Sweet Memory", character: "Emu Otori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/3/33/A_Sweet%2C_Sweet_Memory_T.png/revision/latest/scale-to-width-down/800?cb=20230911080135" },
            Card { id: "airi_718", name: "Lots Of Love For My Junior", character: "Airi Momoi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/73/Lots_Of_Love_For_My_Junior.png/revision/latest/scale-to-width-down/800?cb=20251221111925" },
            Card { id: "an_719", name: "Perfect Score, Perfect Smile", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/82/Perfect_Score%2C_Perfect_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20230920034353" },
            Card { id: "rui_720", name: "Talking At Dusk", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/60/Talking_At_Dusk_T.png/revision/latest/scale-to-width-down/800?cb=20230920031526" },
            Card { id: "mizuki_721", name: "A Detour With You", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2e/A_Detour_With_You_T.png/revision/latest/scale-to-width-down/800?cb=20230920031426" },
            Card { id: "tsukasa_722", name: "Leave It To Me!", character: "Tsukasa Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/9/97/Leave_It_To_Me%21_T.png/revision/latest/scale-to-width-down/800?cb=20230920062522" },
            Card { id: "akito_723", name: "Late-Night Learner", character: "Akito Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/82/Late-Night_Learner.png/revision/latest/scale-to-width-down/800?cb=20230920062527" },
            Card { id: "ichika_724", name: "Brand New Style", character: "Ichika Hoshino", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b8/Brand_New_Style_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20230930030732" },
            Card { id: "saki_725", name: "Brand New Style", character: "Saki Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f4/Brand_New_Style_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20230930030732" },
            Card { id: "honami_726", name: "Brand New Style", character: "Honami Mochizuki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/81/Brand_New_Style_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20230930030732" },
            Card { id: "shiho_727", name: "Brand New Style", character: "Shiho Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/96/Brand_New_Style_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20230930030731" },
            Card { id: "minori_728", name: "Brand New Style", character: "Minori Hanasato", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/67/Brand_New_Style_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20230930030731" },
            Card { id: "haruka_729", name: "Brand New Style", character: "Haruka Kiritani", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Brand_New_Style_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20230930030731" },
            Card { id: "airi_730", name: "Brand New Style", character: "Airi Momoi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c3/Brand_New_Style_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20230930030731" },
            Card { id: "shizuku_731", name: "Brand New Style", character: "Shizuku Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/47/Brand_New_Style_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20230930030731" },
            Card { id: "kohane_732", name: "Brand New Style", character: "Kohane Azusawa", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c7/Brand_New_Style_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20230930030731" },
            Card { id: "an_733", name: "Brand New Style", character: "An Shiraishi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/67/Brand_New_Style_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20230930030731" },
            Card { id: "akito_734", name: "Brand New Style", character: "Akito Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b7/Brand_New_Style_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20230930030730" },
            Card { id: "toya_735", name: "Brand New Style", character: "Toya Aoyagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1d/Brand_New_Style_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20230930030730" },
            Card { id: "tsukasa_736", name: "Brand New Style", character: "Tsukasa Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0f/Brand_New_Style_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20230930030730" },
            Card { id: "emu_737", name: "Brand New Style", character: "Emu Otori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/da/Brand_New_Style_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20230930030730" },
            Card { id: "nene_738", name: "Brand New Style", character: "Nene Kusanagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/db/Brand_New_Style_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20230930030729" },
            Card { id: "rui_739", name: "Brand New Style", character: "Rui Kamishiro", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e2/Brand_New_Style_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20230930030729" },
            Card { id: "kanade_740", name: "Brand New Style", character: "Kanade Yoisaki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/66/Brand_New_Style_%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20230930030729" },
            Card { id: "mafuyu_741", name: "Brand New Style", character: "Mafuyu Asahina", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/90/Brand_New_Style_%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20230930030729" },
            Card { id: "ena_742", name: "Brand New Style", character: "Ena Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2e/Brand_New_Style_%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20230930030729" },
            Card { id: "mizuki_743", name: "Brand New Style", character: "Mizuki Akiyama", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/71/Brand_New_Style_%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20230930030729" },
            Card { id: "miku_744", name: "Original Style", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a5/Original_Style_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20230930030728" },
            Card { id: "rin_745", name: "Original Style", character: "Kagamine Rin", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fa/Original_Style_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20230930030728" },
            Card { id: "len_746", name: "Original Style", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Original_Style_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20230930030728" },
            Card { id: "luka_747", name: "Original Style", character: "Megurine Luka", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b5/Original_Style_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20230930030728" },
            Card { id: "meiko_748", name: "Original Style", character: "MEIKO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4d/Original_Style_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20230930030728" },
            Card { id: "kaito_749", name: "Original Style", character: "KAITO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/70/Original_Style_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20230930030726" },
            Card { id: "miku_750", name: "Brand New School", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2e/Brand_New_School_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20230930031417" },
            Card { id: "miku_751", name: "Brand New Stage", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/04/Brand_New_Stage_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20230930031417" },
            Card { id: "miku_752", name: "Brand New Street", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/de/Brand_New_Street_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20230930031417" },
            Card { id: "miku_753", name: "Brand New Wonderland", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a4/Brand_New_Wonderland_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20230930031417" },
            Card { id: "miku_754", name: "Brand New Empty", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/73/Brand_New_Empty_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20230930031417" },
            Card { id: "luka_755", name: "Brand New School", character: "Megurine Luka", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/86/Brand_New_School_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20230930031417" },
            Card { id: "rin_756", name: "Brand New Stage", character: "Kagamine Rin", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4f/Brand_New_Stage_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20230930031416" },
            Card { id: "len_757", name: "Brand New Street", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fa/Brand_New_Street_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20230930031416" },
            Card { id: "meiko_758", name: "Brand New Street", character: "MEIKO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1d/Brand_New_Street_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20230930031416" },
            Card { id: "kaito_759", name: "Brand New Wonderland", character: "KAITO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/10/Brand_New_Wonderland_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20230930031414" },
            Card { id: "meiko_760", name: "A Name Held Dear", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c7/A_Name_Held_Dear_T.png/revision/latest/scale-to-width-down/800?cb=20230930062309" },
            Card { id: "kaito_761", name: "A Song For The Restless", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/49/A_Song_For_The_Restless_T.png/revision/latest/scale-to-width-down/800?cb=20230930062327" },
            Card { id: "ichika_762", name: "New Beginnings", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/63/New_Beginnings_T.png/revision/latest/scale-to-width-down/800?cb=20230930061708" },
            Card { id: "minori_watching_her_back", name: "Watching Her Back", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Watching_Her_Back_T.png/revision/latest/scale-to-width-down/800?cb=20230930061929" },
            Card { id: "tsukasa_764", name: "We're Classmates?!", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/78/We%27re_Classmates%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20230930061947" },
            Card { id: "kanade_765", name: "Ceremony In The Classroom", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8c/Ceremony_In_The_Classroom_T.png/revision/latest/scale-to-width-down/800?cb=20230930062116" },
            Card { id: "kohane_766", name: "For A New Dawn", character: "Kohane Azusawa", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0a/For_A_New_Dawn_T.png/revision/latest/scale-to-width-down/800?cb=20230930062602" },
            Card { id: "haruka_767", name: "Happy Birthday!! 2023", character: "Haruka Kiritani", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d4/Happy_Birthday%21%21_2023_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20231004151822" },
            Card { id: "akito_768", name: "Flame Passed On", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ef/Flame_Passed_On_T.png/revision/latest/scale-to-width-down/800?cb=20231012080858" },
            Card { id: "kohane_769", name: "Trying To Stay Awake", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/36/Trying_To_Stay_Awake_T.png/revision/latest/scale-to-width-down/800?cb=20231012084904" },
            Card { id: "luka_770", name: "Surprise Challenger", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4e/Surprise_Challenger_T.png/revision/latest/scale-to-width-down/800?cb=20231012085748" },
            Card { id: "toya_771", name: "A Brief Nap", character: "Toya Aoyagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/d/db/A_Brief_Nap_T.png/revision/latest/scale-to-width-down/800?cb=20231012091355" },
            Card { id: "an_772", name: "Hop In!", character: "An Shiraishi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/47/Hop_In%21.png/revision/latest/scale-to-width-down/800?cb=20231012090856" },
            Card { id: "shiho_773", name: "The First Notes", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/ca/The_First_Notes_T.png/revision/latest/scale-to-width-down/800?cb=20231022071719" },
            Card { id: "honami_774", name: "Looking For My Answer", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/37/Looking_For_My_Answer_T.png/revision/latest/scale-to-width-down/800?cb=20231022071811" },
            Card { id: "rin_775", name: "Share Your Memories", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c2/Share_Your_Memories_T.png/revision/latest/scale-to-width-down/800?cb=20231022071905" },
            Card { id: "ichika_776", name: "For The Perfect Sound", character: "Ichika Hoshino", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6f/For_The_Perfect_Sound_T.png/revision/latest/scale-to-width-down/800?cb=20231022083601" },
            Card { id: "saki_777", name: "Excitement Explosion", character: "Saki Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f4/Excitement_Explosion.png/revision/latest/scale-to-width-down/800?cb=20231022083627" },
            Card { id: "honami_778", name: "Happy Birthday!! 2023", character: "Honami Mochizuki", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/eb/Happy_Birthday%21%21_2023_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20231026151946" },
            Card { id: "shizuku_779", name: "By The Hand, To A Dream", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/63/By_The_Hand%2C_To_A_Dream_T.png/revision/latest/scale-to-width-down/800?cb=20231031085308" },
            Card { id: "haruka_780", name: "A Lavish Feast", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bc/A_Lavish_Feast_T.png/revision/latest/scale-to-width-down/800?cb=20231031054928" },
            Card { id: "airi_781", name: "Special Free Time Snapshot!", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f3/Special_Free_Time_Snapshot%21_T.png/revision/latest/scale-to-width-down/800?cb=20231031085216" },
            Card { id: "len_782", name: "Excited For The Journey", character: "Kagamine Len", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/4/43/Excited_For_The_Journey_T.png/revision/latest/scale-to-width-down/800?cb=20231031085517" },
            Card { id: "minori_783", name: "Chasing My Seniors", character: "Minori Hanasato", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/96/Chasing_My_Seniors.png/revision/latest/scale-to-width-down/800?cb=20231031085124" },
            Card { id: "meiko_784", name: "Happy Anniversary!! 2023", character: "MEIKO", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/2/24/Happy_Anniversary%21%21_2023_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20231104163658" },
            Card { id: "kanade_785", name: "Seeing Her In A Child", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6d/Seeing_Her_In_A_Child_T.png/revision/latest/scale-to-width-down/800?cb=20231111125225" },
            Card { id: "mafuyu_786", name: "Like A Heart In My Hands", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/00/Like_A_Heart_In_My_Hands_T.png/revision/latest/scale-to-width-down/800?cb=20231111125518" },
            Card { id: "ena_787", name: "Enjoyable Afternoon, Uncertain Future", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/99/Enjoyable_Afternoon%2C_Uncertain_Future_T.png/revision/latest/scale-to-width-down/800?cb=20231111125552" },
            Card { id: "mizuki_788", name: "You Gotta Come With Me!", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9c/You_Gotta_Come_With_Me%21_T.png/revision/latest/scale-to-width-down/800?cb=20231111125612" },
            Card { id: "miku_789", name: "By The Lakeside", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/32/By_The_Lakeside.png/revision/latest/scale-to-width-down/800?cb=20231111125648" },
            Card { id: "akito_790", name: "Happy Birthday!! 2023", character: "Akito Shinonome", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/c/ca/Happy_Birthday%21%21_2023_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20231111192802" },
            Card { id: "tsukasa_791", name: "A Small Friend With A Big Part", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cf/A_Small_Friend_With_A_Big_Part_T.png/revision/latest/scale-to-width-down/800?cb=20231122092529" },
            Card { id: "rui_792", name: "Piqued Curiosity", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/Piqued_Curiosity_T.png/revision/latest/scale-to-width-down/800?cb=20231122092815" },
            Card { id: "meiko_793", name: "Freewheeler With A Three-Wheeler", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/35/Freewheeler_With_A_Three-Wheeler_T.png/revision/latest/scale-to-width-down/800?cb=20231122092838" },
            Card { id: "emu_794", name: "1920s Girl♪", character: "Emu Otori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7d/1920s_Girl%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20231122092231" },
            Card { id: "nene_795", name: "Nervous Departure", character: "Nene Kusanagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/14/Nervous_Departure.png/revision/latest/scale-to-width-down/800?cb=20231122091817" },
            Card { id: "nene_796", name: "Determined Director", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/60/Determined_Director_T.png/revision/latest/scale-to-width-down/800?cb=20231130080840" },
            Card { id: "akito_797", name: "Committed Actor", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/79/Committed_Actor_T.png/revision/latest/scale-to-width-down/800?cb=20231130081002" },
            Card { id: "len_798", name: "Ideal Protagonist", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/20/Ideal_Protagonist_T.png/revision/latest/scale-to-width-down/800?cb=20231130081103" },
            Card { id: "an_799", name: "Assistant Screenwriter", character: "An Shiraishi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/3/34/Assistant_Screenwriter_T.png/revision/latest/scale-to-width-down/800?cb=20231130084825" },
            Card { id: "toya_800", name: "To The Costuming Team!", character: "Toya Aoyagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/2/24/To_The_Costuming_Team%21.png/revision/latest/scale-to-width-down/800?cb=20231130084903" },
            Card { id: "miku_801", name: "Featuring Hello Kitty", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a9/Featuring_Hello_Kitty_T.png/revision/latest/scale-to-width-down/800?cb=20231205054425" },
            Card { id: "saki_802", name: "Featuring Pompompurin", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b6/Featuring_Pompompurin_T.png/revision/latest/scale-to-width-down/800?cb=20231205054443" },
            Card { id: "airi_803", name: "Featuring My Melody", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fa/Featuring_My_Melody_T.png/revision/latest/scale-to-width-down/800?cb=20231205054457" },
            Card { id: "toya_804", name: "Featuring Pochacco", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/42/Featuring_Pochacco_T.png/revision/latest/scale-to-width-down/800?cb=20231205054511" },
            Card { id: "emu_805", name: "Featuring Cinnamoroll", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/72/Featuring_Cinnamoroll_T.png/revision/latest/scale-to-width-down/800?cb=20231205054525" },
            Card { id: "ena_806", name: "Featuring KUROMI", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/df/Featuring_KUROMI_T.png/revision/latest/scale-to-width-down/800?cb=20231205054538" },
            Card { id: "ichika_807", name: "Featuring Dear Daniel", character: "Ichika Hoshino", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4b/Featuring_Dear_Daniel.png/revision/latest/scale-to-width-down/800?cb=20231205034954" },
            Card { id: "honami_808", name: "Featuring MARRONCREAM", character: "Honami Mochizuki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/65/Featuring_MARRONCREAM.png/revision/latest/scale-to-width-down/800?cb=20231205035609" },
            Card { id: "shiho_809", name: "Featuring SUGARBUNNIES", character: "Shiho Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3a/Featuring_SUGARBUNNIES.png/revision/latest/scale-to-width-down/800?cb=20231205035731" },
            Card { id: "minori_810", name: "Featuring KIRIMICHAN.", character: "Minori Hanasato", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/89/Featuring_KIRIMICHAN..png/revision/latest/scale-to-width-down/800?cb=20231205040311" },
            Card { id: "haruka_811", name: "Featuring Tuxedosam", character: "Haruka Kiritani", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3d/Featuring_Tuxedosam.png/revision/latest/scale-to-width-down/800?cb=20231205040923" },
            Card { id: "shizuku_812", name: "Featuring WISH ME MELL", character: "Shizuku Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8d/Featuring_WISH_ME_MELL.png/revision/latest/scale-to-width-down/800?cb=20231205041324" },
            Card { id: "kohane_813", name: "Featuring COROCOROKURIRIN", character: "Kohane Azusawa", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4c/Featuring_COROCOROKURIRIN.png/revision/latest/scale-to-width-down/800?cb=20231205041459" },
            Card { id: "an_814", name: "Featuring LLOROMANNIC", character: "An Shiraishi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/af/Featuring_LLOROMANNIC.png/revision/latest/scale-to-width-down/800?cb=20231205041607" },
            Card { id: "akito_815", name: "Featuring BAD BADTZ-MARU", character: "Akito Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4b/Featuring_BAD_BADTZ-MARU.png/revision/latest/scale-to-width-down/800?cb=20231205042922" },
            Card { id: "tsukasa_816", name: "Featuring Kerokerokeroppi", character: "Tsukasa Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Featuring_Kerokerokeroppi.png/revision/latest/scale-to-width-down/800?cb=20231205042954" },
            Card { id: "nene_817", name: "Featuring U・SA・HA・NA", character: "Nene Kusanagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/44/Featuring_U%E3%83%BBSA%E3%83%BBHA%E3%83%BBNA.png/revision/latest/scale-to-width-down/800?cb=20231205043710" },
            Card { id: "rui_818", name: "Featuring Hangyodon", character: "Rui Kamishiro", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4a/Featuring_Hangyodon.png/revision/latest/scale-to-width-down/800?cb=20231205043744" },
            Card { id: "kanade_819", name: "Featuring Marumofubiyori", character: "Kanade Yoisaki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/02/Featuring_Marumofubiyori.png/revision/latest/scale-to-width-down/800?cb=20231205043853" },
            Card { id: "mafuyu_820", name: "Featuring Cogimyun", character: "Mafuyu Asahina", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/df/Featuring_Cogimyun.png/revision/latest/scale-to-width-down/800?cb=20231205044238" },
            Card { id: "mizuki_821", name: "Featuring BONBONRIBBON", character: "Mizuki Akiyama", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5d/Featuring_BONBONRIBBON.png/revision/latest/scale-to-width-down/800?cb=20231205044319" },
            Card { id: "rin_822", name: "Featuring Little Twin Stars", character: "Kagamine Rin", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b0/Featuring_Little_Twin_Stars_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20231205044559" },
            Card { id: "len_823", name: "Featuring Little Twin Stars", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d9/Featuring_Little_Twin_Stars_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20231205044605" },
            Card { id: "luka_824", name: "Featuring MY SWEET PIANO", character: "Megurine Luka", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/44/Featuring_MY_SWEET_PIANO.png/revision/latest/scale-to-width-down/800?cb=20231205044749" },
            Card { id: "meiko_825", name: "Featuring nya・ni・nyu・nye・nyon", character: "MEIKO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Featuring_nya%E3%83%BBni%E3%83%BBnyu%E3%83%BBnye%E3%83%BBnyon.png/revision/latest/scale-to-width-down/800?cb=20231205050402" },
            Card { id: "kaito_826", name: "Featuring AHIRUNOPEKKLE", character: "KAITO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/37/Featuring_AHIRUNOPEKKLE.png/revision/latest/scale-to-width-down/800?cb=20231205050442" },
            Card { id: "shizuku_827", name: "Happy Birthday!! 2023", character: "Shizuku Hinomori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/8/89/Happy_Birthday%21%21_2023_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20231205150918" },
            Card { id: "minori_828", name: "Scurry! Dash! Skitter!", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7f/Scurry%21_Dash%21_Skitter%21_T.png/revision/latest/scale-to-width-down/800?cb=20231210043857" },
            Card { id: "shiho_829", name: "Concealed Joy", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/dc/Concealed_Joy_T.png/revision/latest/scale-to-width-down/800?cb=20231210043913" },
            Card { id: "luka_830", name: "Greetings Are Idol 101", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f5/Greetings_Are_Idol_101_T.png/revision/latest/scale-to-width-down/800?cb=20231210043929" },
            Card { id: "ichika_831", name: "Be Careful Of Snatching!", character: "Ichika Hoshino", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/15/Be_Careful_Of_Snatching%21_T.png/revision/latest/scale-to-width-down/800?cb=20231210064837" },
            Card { id: "haruka_832", name: "Plotting A Surprise", character: "Haruka Kiritani", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4b/Plotting_A_Surprise.png/revision/latest/scale-to-width-down/800?cb=20231210064858" },
            Card { id: "kanade_833", name: "Memory Of A Warm Melody", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/96/Memory_Of_A_Warm_Melody_T.png/revision/latest/scale-to-width-down/800?cb=20231220071311" },
            Card { id: "mafuyu_834", name: "The Truth Comes Out", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/03/The_Truth_Comes_Out_T.png/revision/latest/scale-to-width-down/800?cb=20231220071345" },
            Card { id: "kaito_835", name: "I Can't Sit Back", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/03/I_Can%27t_Sit_Back_T.png/revision/latest/scale-to-width-down/800?cb=20231220071412" },
            Card { id: "ena_836", name: "Gloomy Afternoon", character: "Ena Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fd/Gloomy_Afternoon_T.png/revision/latest/scale-to-width-down/800?cb=20231220071439" },
            Card { id: "rin_837", name: "Coloring SEKAI", character: "Kagamine Rin", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7e/Coloring_SEKAI.png/revision/latest/scale-to-width-down/800?cb=20231220071451" },
            Card { id: "rin_838", name: "Happy Anniversary!! 2023", character: "Kagamine Rin", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5f/Happy_Anniversary%21%21_2023_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20231226171355" },
            Card { id: "len_839", name: "Happy Anniversary!! 2023", character: "Kagamine Len", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e4/Happy_Anniversary%21%21_2023_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20231226171657" },
            Card { id: "minori_each_dream", name: "Each Dream Weaves Another", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/81/Each_Dream_Weaves_Another_T.png/revision/latest/scale-to-width-down/800?cb=20240102194222" },
            Card { id: "shizuku_841", name: "Butterflies Not To Forget", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/71/Butterflies_Not_To_Forget_T.png/revision/latest/scale-to-width-down/800?cb=20240102194418" },
            Card { id: "mizuki_842", name: "Encouraged By Kindness", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d1/Encouraged_By_Kindness_T.png/revision/latest/scale-to-width-down/800?cb=20240102193936" },
            Card { id: "shiho_843", name: "With Some Embarrassment", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b9/With_Some_Embarrassment_T.png/revision/latest/scale-to-width-down/800?cb=20240102193752" },
            Card { id: "meiko_844", name: "Teach Us, Ms. Shiho!", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ef/Teach_Us%2C_Ms._Shiho%21_T.png/revision/latest/scale-to-width-down/800?cb=20240102193538" },
            Card { id: "mafuyu_845", name: "Stretch Our Legs A Little", character: "Mafuyu Asahina", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1f/Stretch_Our_Legs_A_Little_T.png/revision/latest/scale-to-width-down/800?cb=20231231180825" },
            Card { id: "saki_846", name: "A Year's Worth Of Thanks", character: "Saki Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b1/A_Year%27s_Worth_Of_Thanks.png/revision/latest/scale-to-width-down/800?cb=20231231180833" },
            Card { id: "shiho_847", name: "Happy Birthday!! 2024", character: "Shiho Hinomori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/a/aa/Happy_Birthday%21%21_2024_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20240107232216" },
            Card { id: "kohane_848", name: "Into An Exciting Future", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f5/Into_An_Exciting_Future_T.png/revision/latest/scale-to-width-down/800?cb=20240109064457" },
            Card { id: "an_849", name: "Where They Couldn't Go", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3e/Where_They_Couldn%27t_Go_T.png/revision/latest/scale-to-width-down/800?cb=20240109064531" },
            Card { id: "akito_850", name: "Unyielding Resolve", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f7/Unyielding_Resolve_T.png/revision/latest/scale-to-width-down/800?cb=20240109064604" },
            Card { id: "toya_851", name: "Vivid Color", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/43/Vivid_Color_T.png/revision/latest/scale-to-width-down/800?cb=20240109064632" },
            Card { id: "len_852", name: "To Give Them Strength", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d8/To_Give_Them_Strength.png/revision/latest/scale-to-width-down/800?cb=20240109120402" },
            Card { id: "meiko_853", name: "The Same Excitement", character: "MEIKO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6a/The_Same_Excitement.png/revision/latest/scale-to-width-down/800?cb=20240109120457" },
            Card { id: "rui_854", name: "Words Overheard", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b3/Words_Overheard_T.png/revision/latest/scale-to-width-down/800?cb=20240123034528" },
            Card { id: "nene_855", name: "I'm Used To Setup Now", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4f/I%27m_Used_To_Setup_Now_T.png/revision/latest/scale-to-width-down/800?cb=20240123040017" },
            Card { id: "rin_856", name: "Lit By The Screen", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/72/Lit_By_The_Screen_T.png/revision/latest/scale-to-width-down/800?cb=20240123050212" },
            Card { id: "tsukasa_857", name: "Meat Gives You Energy!", character: "Tsukasa Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/72/Meat_Gives_You_Energy%21_T.png/revision/latest/scale-to-width-down/800?cb=20240123062018" },
            Card { id: "emu_858", name: "Group Film Viewing☆", character: "Emu Otori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b3/Group_Film_Viewing%E2%98%86.png/revision/latest/scale-to-width-down/800?cb=20240123062040" },
            Card { id: "mafuyu_859", name: "Happy Birthday!! 2024", character: "Mafuyu Asahina", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/1/16/Happy_Birthday%21%21_2024_%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20240126150640" },
            Card { id: "kanade_860", name: "Happy Birthday!! 2024", character: "Kanade Yoisaki", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/8/83/Happy_Birthday%21%21_2024_%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20240209150238" },
            Card { id: "kohane_861", name: "Getting Her The Best Chocolate", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f5/Getting_Her_The_Best_Chocolate_T.png/revision/latest/scale-to-width-down/800?cb=20240131104626" },
            Card { id: "haruka_862", name: "Dark Colors For A Mature Look", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/68/Dark_Colors_For_A_Mature_Look_T.png/revision/latest/scale-to-width-down/800?cb=20240131104716" },
            Card { id: "ena_863", name: "Luxury Makeup Session", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/41/Luxury_Makeup_Session_T.png/revision/latest/scale-to-width-down/800?cb=20240131105207" },
            Card { id: "toya_864", name: "Trying My Hand At Modeling!", character: "Toya Aoyagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/69/Trying_My_Hand_At_Modeling%21_T.png/revision/latest/scale-to-width-down/800?cb=20240131110708" },
            Card { id: "luka_865", name: "Photo Contest in SEKAI!", character: "Megurine Luka", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b0/Photo_Contest_in_SEKAI%21.png/revision/latest/scale-to-width-down/800?cb=20240131111225" },
            Card { id: "luka_866", name: "Happy Anniversary!! 2024", character: "Megurine Luka", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a1/Happy_Anniversary%21%21_2024_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20240129150532" },
            Card { id: "honami_867", name: "Guiding Resolve", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7b/Guiding_Resolve_T.png/revision/latest/scale-to-width-down/800?cb=20240210090239" },
            Card { id: "ichika_868", name: "Take Your Time", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/47/Take_Your_Time_T.png/revision/latest/scale-to-width-down/800?cb=20240210090341" },
            Card { id: "kaito_869", name: "Pick A Side!", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/35/Pick_A_Side%21_T.png/revision/latest/scale-to-width-down/800?cb=20240210090500" },
            Card { id: "shiho_870", name: "Imagining That Smile", character: "Shiho Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b8/Imagining_That_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20240210090544" },
            Card { id: "saki_871", name: "What I Want From A Leader?", character: "Saki Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/53/What_I_Want_From_A_Leader%3F.png/revision/latest/scale-to-width-down/800?cb=20240210090613" },
            Card { id: "kaito_872", name: "Happy Anniversary!! 2024", character: "KAITO", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b2/Happy_Anniversary%21%21_2024_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20240216180610" },
            Card { id: "minori_873", name: "Painful Honesty", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/56/Painful_Honesty_T.png/revision/latest/scale-to-width-down/800?cb=20240220050827" },
            Card { id: "haruka_874", name: "Older Than It Looks", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/ce/Older_Than_It_Looks_T.png/revision/latest/scale-to-width-down/800?cb=20240220051018" },
            Card { id: "miku_875", name: "Marks With A Message", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1b/Marks_With_A_Message_T.png/revision/latest/scale-to-width-down/800?cb=20240220051141" },
            Card { id: "airi_876", name: "Service With A Smile", character: "Airi Momoi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/3/37/Service_With_A_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20240220085701" },
            Card { id: "shizuku_877", name: "Fun With Layout Planning", character: "Shizuku Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f8/Fun_With_Layout_Planning.png/revision/latest/scale-to-width-down/800?cb=20240220085549" },
            Card { id: "kanade_878", name: "A Cup For You", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e3/A_Cup_For_You_T.png/revision/latest/scale-to-width-down/800?cb=20240229040439" },
            Card { id: "ichika_879", name: "Before A Troubled Pair", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ad/Before_A_Troubled_Pair_T.png/revision/latest/scale-to-width-down/800?cb=20240229040455" },
            Card { id: "mafuyu_880", name: "Bubbles Of Solace", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c0/Bubbles_Of_Solace_T.png/revision/latest/scale-to-width-down/800?cb=20240229040813" },
            Card { id: "minori_881", name: "Look What Else They Have!", character: "Minori Hanasato", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/09/Look_What_Else_They_Have%21_T.png/revision/latest/scale-to-width-down/800?cb=20240229063843" },
            Card { id: "airi_882", name: "Even If Just With Words", character: "Airi Momoi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e9/Even_If_Just_With_Words.png/revision/latest/scale-to-width-down/800?cb=20240229063725" },
            Card { id: "kohane_883", name: "Happy Birthday!! 2024", character: "Kohane Azusawa", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/2/22/Happy_Birthday%21%21_2024_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20240301151525" },
            Card { id: "tsukasa_884", name: "Reaching For Great Heights", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/57/Reaching_For_Great_Heights_T.png/revision/latest/scale-to-width-down/800?cb=20240308052115" },
            Card { id: "emu_885", name: "Let's Think Together", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7e/Let%27s_Think_Together_T.png/revision/latest/scale-to-width-down/800?cb=20240308052158" },
            Card { id: "nene_886", name: "Who We Want To Be", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fd/Who_We_Want_To_Be_T.png/revision/latest/scale-to-width-down/800?cb=20240308052246" },
            Card { id: "rui_887", name: "A Greeting In Return", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/00/A_Greeting_In_Return_T.png/revision/latest/scale-to-width-down/800?cb=20240308052337" },
            Card { id: "kaito_888", name: "The Feelings I've Watched Over", character: "KAITO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/30/The_Feelings_I%27ve_Watched_Over.png/revision/latest/scale-to-width-down/800?cb=20240308112034" },
            Card { id: "airi_889", name: "Happy Birthday!! 2024", character: "Airi Momoi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/0/07/Happy_Birthday%21%21_2024_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20240318162751" },
            Card { id: "toya_890", name: "My Shackles Are The Key", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a7/My_Shackles_Are_The_Key_T.png/revision/latest/scale-to-width-down/800?cb=20240322052816" },
            Card { id: "an_891", name: "Swaying On The Road At Dusk", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0f/Swaying_On_The_Road_At_Dusk_T.png/revision/latest/scale-to-width-down/800?cb=20240322052726" },
            Card { id: "meiko_892", name: "Because They're Important", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/18/Because_They%27re_Important_T.png/revision/latest/scale-to-width-down/800?cb=20240322085445" },
            Card { id: "kaito_893", name: "Supportive Through Struggles", character: "KAITO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1a/Supportive_Through_Struggles_T.png/revision/latest/scale-to-width-down/800?cb=20240322061712" },
            Card { id: "kohane_894", name: "I'll Tell You Lots!", character: "Kohane Azusawa", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/84/I%27ll_Tell_You_Lots%21.png/revision/latest/scale-to-width-down/800?cb=20240322061903" },
            Card { id: "saki_895", name: "Wishes Take Flight", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/43/Wishes_Take_Flight_T.png/revision/latest/scale-to-width-down/800?cb=20240330035741" },
            Card { id: "tsukasa_896", name: "Our Way Home", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a5/Our_Way_Home_T.png/revision/latest/scale-to-width-down/800?cb=20240330035845" },
            Card { id: "emu_897", name: "A Momentary Reunion", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/45/A_Momentary_Reunion_T.png/revision/latest/scale-to-width-down/800?cb=20240330041457" },
            Card { id: "akito_898", name: "Tag Terror", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b7/Tag_Terror_T.png/revision/latest/scale-to-width-down/800?cb=20240330041726" },
            Card { id: "honami_899", name: "Fluffy Break Time", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/ff/Fluffy_Break_Time_T.png/revision/latest/scale-to-width-down/800?cb=20240330044933" },
            Card { id: "kaito_900", name: "A Curious Rascal", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/39/A_Curious_Rascal_T.png/revision/latest/scale-to-width-down/800?cb=20240330042743" },
            Card { id: "minori_901", name: "All Tuckered Out", character: "Minori Hanasato", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/59/All_Tuckered_Out_T.png/revision/latest/scale-to-width-down/800?cb=20240330063138" },
            Card { id: "rui_902", name: "An Unexpected Find!", character: "Rui Kamishiro", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c6/An_Unexpected_Find%21.png/revision/latest/scale-to-width-down/800?cb=20240330063259" },
            Card { id: "ena_903", name: "The Emotions In The Art", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8b/The_Emotions_In_The_Art_T.png/revision/latest/scale-to-width-down/800?cb=20240410115948" },
            Card { id: "mafuyu_904", name: "Leisurely Preparations", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6e/Leisurely_Preparations_T.png/revision/latest/scale-to-width-down/800?cb=20240410115707" },
            Card { id: "len_905", name: "An Intriguing Exhibition", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5a/An_Intriguing_Exhibition_T.png/revision/latest/scale-to-width-down/800?cb=20240410115530" },
            Card { id: "kanade_906", name: "Early Morning Struggles", character: "Kanade Yoisaki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/07/Early_Morning_Struggles_T.png/revision/latest/scale-to-width-down/800?cb=20240410115128" },
            Card { id: "mizuki_907", name: "The Flavor You Deserve", character: "Mizuki Akiyama", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/92/The_Flavor_You_Deserve.png/revision/latest/scale-to-width-down/800?cb=20250410121324" },
            Card { id: "minori_908", name: "Happy Birthday!! 2024", character: "Minori Hanasato", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2f/Happy_Birthday%21%21_2024_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20240413152651" },
            Card { id: "saki_909", name: "In My Empty Room", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/38/In_My_Empty_Room_T.png/revision/latest/scale-to-width-down/800?cb=20240420033338" },
            Card { id: "shiho_910", name: "Snacks In Hand", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4b/Snacks_In_Hand_T.png/revision/latest/scale-to-width-down/800?cb=20240420033525" },
            Card { id: "meiko_911", name: "Who We Are", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7c/Who_We_Are_T.png/revision/latest/scale-to-width-down/800?cb=20240420033554" },
            Card { id: "ichika_912", name: "No Answers Tonight", character: "Ichika Hoshino", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/53/No_Answers_Tonight_T.png/revision/latest/scale-to-width-down/800?cb=20240420061548" },
            Card { id: "honami_913", name: "Let's All Get Along♪", character: "Honami Mochizuki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b9/Let%27s_All_Get_Along%E2%99%AA.png/revision/latest/scale-to-width-down/800?cb=20240420061559" },
            Card { id: "ena_914", name: "Happy Birthday!! 2024", character: "Ena Shinonome", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/3/34/Happy_Birthday%21%21_2024_%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20240429183552" },
            Card { id: "an_915", name: "The Time Has Come", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e2/The_Time_Has_Come_T.png/revision/latest/scale-to-width-down/800?cb=20240430074120" },
            Card { id: "kohane_916", name: "Accepting It All", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cd/Accepting_It_All_T.png/revision/latest/scale-to-width-down/800?cb=20240430074529" },
            Card { id: "toya_917", name: "Fear That I've Felt", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4c/Fear_That_I%27ve_Felt_T.png/revision/latest/scale-to-width-down/800?cb=20240430074255" },
            Card { id: "luka_918", name: "Lay Your Feelings Bare", character: "Megurine Luka", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b1/Lay_Your_Feelings_Bare_T.png/revision/latest/scale-to-width-down/800?cb=20240430091354" },
            Card { id: "akito_919", name: "I Won't Miss It Next Time", character: "Akito Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cf/I_Won%27t_Miss_It_Next_Time.png/revision/latest/scale-to-width-down/800?cb=20240430091154" },
            Card { id: "saki_920", name: "Happy Birthday!! 2024", character: "Saki Tenma", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/4/47/Happy_Birthday%21%21_2024_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20240508170031" },
            Card { id: "minori_all_ive_felt", name: "All I've Felt", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/20/All_I%27ve_Felt_T.png/revision/latest/scale-to-width-down/800?cb=20240509060114" },
            Card { id: "haruka_922", name: "Hope Delivered", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/31/Hope_Delivered_T.png/revision/latest/scale-to-width-down/800?cb=20240509042952" },
            Card { id: "airi_923", name: "An Ordinary Moment", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d9/An_Ordinary_Moment_T.png/revision/latest/scale-to-width-down/800?cb=20240509055802" },
            Card { id: "shizuku_924", name: "Reaching Out To Something", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/42/Reaching_Out_To_Something_T.png/revision/latest/scale-to-width-down/800?cb=20240509043857" },
            Card { id: "rin_925", name: "Mystery Path Discovered?!", character: "Kagamine Rin", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0a/Mystery_Path_Discovered%3F%21.png/revision/latest/scale-to-width-down/800?cb=20240509131120" },
            Card { id: "tsukasa_926", name: "Happy Birthday!! 2024", character: "Tsukasa Tenma", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Happy_Birthday%21%21_2024_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20240516151648" },
            Card { id: "emu_927", name: "Smirk Of A Winner", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Smirk_Of_A_Winner_T.png/revision/latest/scale-to-width-down/800?cb=20240523052725" },
            Card { id: "tsukasa_928", name: "Sprinting For Stardom!", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fe/Sprinting_For_Stardom%21_T.png/revision/latest/scale-to-width-down/800?cb=20240523052932" },
            Card { id: "len_929", name: "Joint Training!", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7e/Joint_Training%21_T.png/revision/latest/scale-to-width-down/800?cb=20240523053206" },
            Card { id: "rui_930", name: "Tengu Swordsmanship", character: "Rui Kamishiro", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1c/Tengu_Swordsmanship_T.png/revision/latest/scale-to-width-down/800?cb=20240523062536" },
            Card { id: "nene_931", name: "Understanding Tokiwa Gozen", character: "Nene Kusanagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8a/Understanding_Tokiwa_Gozen.png/revision/latest/scale-to-width-down/800?cb=20240523062719" },
            Card { id: "toya_932", name: "Happy Birthday!! 2024", character: "Toya Aoyagi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6c/Happy_Birthday%21%21_2024_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20240524150309" },
            Card { id: "minori_transform", name: "Watch Me Transform!", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4c/Watch_Me_Transform%21_T.png/revision/latest/scale-to-width-down/800?cb=20240531050532" },
            Card { id: "nene_934", name: "Into A Magical Dress", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2f/Into_A_Magical_Dress_T.png/revision/latest/scale-to-width-down/800?cb=20240531050618" },
            Card { id: "luka_935", name: "Fluffy Dream Wedding", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ad/Fluffy_Dream_Wedding_T.png/revision/latest/scale-to-width-down/800?cb=20240531050710" },
            Card { id: "shiho_936", name: "Any Fun Stories?", character: "Shiho Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/52/Any_Fun_Stories%3F_T.png/revision/latest/scale-to-width-down/800?cb=20240531071027" },
            Card { id: "ena_937", name: "Secondhand Ticket", character: "Ena Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/2/24/Secondhand_Ticket.png/revision/latest/scale-to-width-down/800?cb=20240531071253" },
            Card { id: "haruka_938", name: "Get Closer & Work Together", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0d/Get_Closer_%26_Work_Together_T.png/revision/latest/scale-to-width-down/800?cb=20240610060025" },
            Card { id: "shizuku_939", name: "Cooking To Give You Energy♪", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/14/Cooking_To_Give_You_Energy%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20240610060239" },
            Card { id: "kaito_940", name: "The Ultimate Performance", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/40/The_Ultimate_Performance_T.png/revision/latest/scale-to-width-down/800?cb=20240610060515" },
            Card { id: "airi_941", name: "Pro Give And Take", character: "Airi Momoi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3f/Pro_Give_And_Take_T.png/revision/latest/scale-to-width-down/800?cb=20240610062344" },
            Card { id: "len_942", name: "Let Individuality Shine", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/76/Let_Individuality_Shine.png/revision/latest/scale-to-width-down/800?cb=20240610062409" },
            Card { id: "mafuyu_943", name: "A Warm Hand", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/db/A_Warm_Hand_T.png/revision/latest/scale-to-width-down/800?cb=20240620041303" },
            Card { id: "mizuki_944", name: "Wanted To Say It In Person", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e9/Wanted_To_Say_It_In_Person_T.png/revision/latest/scale-to-width-down/800?cb=20240620040835" },
            Card { id: "rin_945", name: "First Thunder", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/24/First_Thunder_T.png/revision/latest/scale-to-width-down/800?cb=20240620042052" },
            Card { id: "ena_946", name: "Evident Emotion & Effort", character: "Ena Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3f/Evident_Emotion_%26_Effort_T.png/revision/latest/scale-to-width-down/800?cb=20240620061417" },
            Card { id: "kanade_947", name: "Wishing Her A Restful Night", character: "Kanade Yoisaki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1f/Wishing_Her_A_Restful_Night.png/revision/latest/scale-to-width-down/800?cb=20240620061523" },
            Card { id: "rui_948", name: "Happy Birthday!! 2024", character: "Rui Kamishiro", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/1/18/Happy_Birthday%21%21_2024_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20240623150002" },
            Card { id: "kanade_949", name: "Memories Reclaimed", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/60/Memories_Reclaimed_T.png/revision/latest/scale-to-width-down/800?cb=20240630030117" },
            Card { id: "meiko_950", name: "Feeling What My Selves Feel", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/52/Feeling_What_My_Selves_Feel_T.png/revision/latest/scale-to-width-down/800?cb=20240630030048" },
            Card { id: "kohane_951", name: "A Heart-Pounding World", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f0/A_Heart-Pounding_World_T.png/revision/latest/scale-to-width-down/800?cb=20240630030153" },
            Card { id: "akito_952", name: "Huddle Of Resolve", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bb/Huddle_Of_Resolve_T.png/revision/latest/scale-to-width-down/800?cb=20240630030219" },
            Card { id: "miku_953", name: "Beyond That Door", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Beyond_That_Door_T.png/revision/latest/scale-to-width-down/800?cb=20240630030245" },
            Card { id: "an_954", name: "What I Want To Tell You", character: "An Shiraishi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c2/What_I_Want_To_Tell_You_T.png/revision/latest/scale-to-width-down/800?cb=20240630085739" },
            Card { id: "toya_955", name: "Don't Let It End Yet", character: "Toya Aoyagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6d/Don%27t_Let_It_End_Yet.png/revision/latest/scale-to-width-down/800?cb=20240630085903" },
            Card { id: "tsukasa_956", name: "A Moment All Its Own", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3f/A_Moment_All_Its_Own_T.png/revision/latest/scale-to-width-down/800?cb=20240709030251" },
            Card { id: "rui_957", name: "Stoic Villain?", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/80/Stoic_Villain%3F_T.png/revision/latest/scale-to-width-down/800?cb=20240709030405" },
            Card { id: "luka_958", name: "From The Watchtower", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ac/From_The_Watchtower_T.png/revision/latest/scale-to-width-down/800?cb=20240709030458" },
            Card { id: "emu_959", name: "Beware Of Thieves!", character: "Emu Otori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/50/Beware_Of_Thieves%21_T.png/revision/latest/scale-to-width-down/800?cb=20240709062636" },
            Card { id: "nene_960", name: "Swept Up In The Edo Streets", character: "Nene Kusanagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8b/Swept_Up_In_The_Edo_Streets.png/revision/latest/scale-to-width-down/800?cb=20240709062827" },
            Card { id: "ichika_961", name: "Our Route Ahead", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1d/Our_Route_Ahead_T.png/revision/latest/scale-to-width-down/800?cb=20240717030036" },
            Card { id: "saki_962", name: "Because We're Together", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/08/Because_We%27re_Together_T.png/revision/latest/scale-to-width-down/800?cb=20240717030104" },
            Card { id: "honami_963", name: "What I Couldn't Say", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/84/What_I_Couldn%27t_Say_T.png/revision/latest/scale-to-width-down/800?cb=20240717030132" },
            Card { id: "shiho_964", name: "When To Board This Train", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a6/When_To_Board_This_Train_T.png/revision/latest/scale-to-width-down/800?cb=20240818143423" },
            Card { id: "luka_965", name: "Starting Point", character: "Megurine Luka", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4c/Starting_Point.png/revision/latest/scale-to-width-down/800?cb=20240717114032" },
            Card { id: "nene_966", name: "Happy Birthday!! 2024", character: "Nene Kusanagi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c0/Happy_Birthday%21%21_2024_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20240719154703" },
            Card { id: "an_967", name: "Happy Birthday!! 2024", character: "An Shiraishi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/9/96/Happy_Birthday%21%21_2024_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20240725160147" },
            Card { id: "airi_968", name: "Shine On Me", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a8/Shine_On_Me_T.png/revision/latest/scale-to-width-down/800?cb=20240731030122" },
            Card { id: "haruka_969", name: "Cheeky Junior!", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/54/Cheeky_Junior%21_T.png/revision/latest/scale-to-width-down/800?cb=20240731030320" },
            Card { id: "shizuku_970", name: "A Special Spell", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f6/A_Special_Spell_T.png/revision/latest/scale-to-width-down/800?cb=20240731030440" },
            Card { id: "rin_971", name: "Adding My Message!", character: "Kagamine Rin", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2e/Adding_My_Message%21_T.png/revision/latest/scale-to-width-down/800?cb=20240731064943" },
            Card { id: "minori_972", name: "To Sparkle More", character: "Minori Hanasato", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f0/To_Sparkle_More.png/revision/latest/scale-to-width-down/800?cb=20240731071624" },
            Card { id: "toya_973", name: "Shared Admiration", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/17/Shared_Admiration_T.png/revision/latest/scale-to-width-down/800?cb=20240809030751" },
            Card { id: "kanade_974", name: "Mouthpiece Challenge!", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/ca/Mouthpiece_Challenge%21_T.png/revision/latest/scale-to-width-down/800?cb=20240809030832" },
            Card { id: "an_975", name: "Don't Forget The Smile", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/10/Don%27t_Forget_The_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20240809030938" },
            Card { id: "mafuyu_976", name: "Ticket Serendipity", character: "Mafuyu Asahina", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ad/Ticket_Serendipity_T.png/revision/latest/scale-to-width-down/800?cb=20240809065120" },
            Card { id: "saki_977", name: "Old Piano Trio", character: "Saki Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6f/Old_Piano_Trio.png/revision/latest/scale-to-width-down/800?cb=20240809065202" },
            Card { id: "ichika_978", name: "Happy Birthday!! 2024", character: "Ichika Hoshino", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/0/09/Happy_Birthday%21%21_2024_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20260818061919" },
            Card { id: "miku_979", name: "Entrusted Feelings", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3e/Entrusted_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20240817030045" },
            Card { id: "rin_980", name: "Cheering Front And Center!", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e0/Cheering_Front_And_Center%21_T.png/revision/latest/scale-to-width-down/800?cb=20240817030116" },
            Card { id: "len_981", name: "Always The Best Partners", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b7/Always_The_Best_Partners_T.png/revision/latest/scale-to-width-down/800?cb=20240817030147" },
            Card { id: "luka_982", name: "Being There", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e9/Being_There_T.png/revision/latest/scale-to-width-down/800?cb=20240817030217" },
            Card { id: "meiko_983", name: "With A Soothing Fragrance", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0e/With_A_Soothing_Fragrance_T.png/revision/latest/scale-to-width-down/800?cb=20240817030253" },
            Card { id: "kaito_984", name: "Wanting To Give A Push", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/58/Wanting_To_Give_A_Push_T.png/revision/latest/scale-to-width-down/800?cb=20240817030315" },
            Card { id: "mizuki_985", name: "Happy Birthday!! 2024", character: "Mizuki Akiyama", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ea/Happy_Birthday%21%21_2024_%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20240826153151" },
            Card { id: "miku_986", name: "Happy Anniversary!! 2024", character: "Hatsune Miku", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4b/Happy_Anniversary%21%21_2024_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20240830150029" },
            Card { id: "emu_987", name: "I'm The Meow-Meow Monster!", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/51/I%27m_The_Meow-Meow_Monster%21_T.png/revision/latest/scale-to-width-down/800?cb=20240831030118" },
            Card { id: "mafuyu_988", name: "Cat-Eared Guide", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8b/Cat-Eared_Guide_T.png/revision/latest/scale-to-width-down/800?cb=20240831030233" },
            Card { id: "honami_989", name: "Test Of Courage 2?!", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/49/Test_Of_Courage_2%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20240831030347" },
            Card { id: "shizuku_990", name: "Careful Stitching", character: "Shizuku Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8c/Careful_Stitching_T.png/revision/latest/scale-to-width-down/800?cb=20240831061642" },
            Card { id: "mizuki_991", name: "For A Jolly Test Of Courage!", character: "Mizuki Akiyama", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/41/For_A_Jolly_Test_Of_Courage%21.png/revision/latest/scale-to-width-down/800?cb=20240831061715" },
            Card { id: "emu_992", name: "Happy Birthday!! 2024", character: "Emu Otori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2e/Happy_Birthday%21%21_2024_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20240908150154" },
            Card { id: "haruka_993", name: "You Give Me Wings", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/12/You_Give_Me_Wings_T.png/revision/latest/scale-to-width-down/800?cb=20240910030043" },
            Card { id: "akito_994", name: "Post-Competition Feast", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/82/Post-Competition_Feast_T.png/revision/latest/scale-to-width-down/800?cb=20240910030303" },
            Card { id: "tsukasa_995", name: "Training With A Buddy!", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Training_With_A_Buddy%21_T.png/revision/latest/scale-to-width-down/800?cb=20240910030402" },
            Card { id: "meiko_996", name: "Training For A Dream♪", character: "MEIKO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a6/Training_For_A_Dream%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20240910061059" },
            Card { id: "an_997", name: "Have No Regrets", character: "An Shiraishi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fa/Have_No_Regrets.png/revision/latest/scale-to-width-down/800?cb=20240910061212" },
            Card { id: "ichika_998", name: "Meeting Miku", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/03/Meeting_Miku_T.png/revision/latest/scale-to-width-down/800?cb=20240920030517" },
            Card { id: "saki_999", name: "Our Dreams Back Then", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9b/Our_Dreams_Back_Then_T.png/revision/latest/scale-to-width-down/800?cb=20240920030608" },
            Card { id: "len_1000", name: "Swimming In Cider", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d8/Swimming_In_Cider_T.png/revision/latest/scale-to-width-down/800?cb=20240920030748" },
            Card { id: "honami_1001", name: "Discovering The Joys Of Drumming", character: "Honami Mochizuki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/67/Discovering_The_Joys_Of_Drumming_T.png/revision/latest/scale-to-width-down/800?cb=20240920090531" },
            Card { id: "shiho_1002", name: "Unchanging Feelings", character: "Shiho Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b5/Unchanging_Feelings.png/revision/latest/scale-to-width-down/800?cb=20240920085329" },
            Card { id: "rui_1003", name: "Admiring My Treasures", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/02/Admiring_My_Treasures_T.png/revision/latest/scale-to-width-down/800?cb=20240930030836" },
            Card { id: "rin_1004", name: "Unfamiliar Versions Of Me", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/be/Unfamiliar_Versions_Of_Me_T.png/revision/latest/scale-to-width-down/800?cb=20240930030926" },
            Card { id: "nene_1005", name: "A Dream On A Melody", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a2/A_Dream_On_A_Melody_T.png/revision/latest/scale-to-width-down/800?cb=20240930030537" },
            Card { id: "shiho_1006", name: "Not Used To Makeup", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ad/Not_Used_To_Makeup_T.png/revision/latest/scale-to-width-down/800?cb=20240930030652" },
            Card { id: "airi_1007", name: "A Song Of Courage", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f4/A_Song_Of_Courage_T.png/revision/latest/scale-to-width-down/800?cb=20240930030735" },
            Card { id: "toya_1008", name: "After-School Assistance", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/38/After-School_Assistance_T.png/revision/latest/scale-to-width-down/800?cb=20240930030801" },
            Card { id: "ena_1009", name: "Restock Time!", character: "Ena Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0b/Restock_Time%21_T.png/revision/latest/scale-to-width-down/800?cb=20240930060225" },
            Card { id: "haruka_1010", name: "Happy Birthday!! 2024", character: "Haruka Kiritani", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/d/dc/Happy_Birthday%21%21_2024_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20241004150010" },
            Card { id: "mizuki_1011", name: "It's All Over", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/ba/It%27s_All_Over_T.png/revision/latest/scale-to-width-down/800?cb=20241012090853" },
            Card { id: "ena_1012", name: "In Excruciating Twilight", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4e/In_Excruciating_Twilight_T.png/revision/latest/scale-to-width-down/800?cb=20241012091014" },
            Card { id: "kaito_1013", name: "Icy Quarrel", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d8/Icy_Quarrel_T.png/revision/latest/scale-to-width-down/800?cb=20241012091123" },
            Card { id: "mafuyu_1014", name: "Tasting Some Serious Squid", character: "Mafuyu Asahina", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/11/Tasting_Some_Serious_Squid_T.png/revision/latest/scale-to-width-down/800?cb=20241012095623" },
            Card { id: "kanade_1015", name: "We're Forgetting Something", character: "Kanade Yoisaki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bf/We%27re_Forgetting_Something.png/revision/latest/scale-to-width-down/800?cb=20241225231536" },
            Card { id: "akito_1016", name: "Burnout", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/dd/Burnout_T.png/revision/latest/scale-to-width-down/800?cb=20241021030119" },
            Card { id: "kohane_1017", name: "To Be Worthy", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/81/To_Be_Worthy_T.png/revision/latest/scale-to-width-down/800?cb=20241021030146" },
            Card { id: "an_1018", name: "Gotta Be An English Master!", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4a/Gotta_Be_An_English_Master%21_T.png/revision/latest/scale-to-width-down/800?cb=20241021030224" },
            Card { id: "kaito_1019", name: "If You Want Heat", character: "KAITO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c9/If_You_Want_Heat_T.png/revision/latest/scale-to-width-down/800?cb=20241021092650" },
            Card { id: "toya_1020", name: "It's Invisible, But There", character: "Toya Aoyagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3c/It%27s_Invisible%2C_But_There.png/revision/latest/scale-to-width-down/800?cb=20241021091932" },
            Card { id: "saki_1021", name: "Fun, Happy Music", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Fun%2C_Happy_Music_T.png/revision/latest/scale-to-width-down/800?cb=20241031031555" },
            Card { id: "honami_1021", name: "Happy Birthday!! 2024", character: "Honami Mochizuki", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6f/Happy_Birthday%21%21_2024_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20241026150131" },
            Card { id: "ichika_1022", name: "A Different Me", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d8/A_Different_Me_T.png/revision/latest/scale-to-width-down/800?cb=20241031031556" },
            Card { id: "honami_1023", name: "On The Music Video Set", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/93/On_The_Music_Video_Set_T.png/revision/latest/scale-to-width-down/800?cb=20241031031555" },
            Card { id: "luka_1025", name: "Their Music Video", character: "Megurine Luka", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8b/Their_Music_Video_T.png/revision/latest/scale-to-width-down/800?cb=20241031080918" },
            Card { id: "shiho_1026", name: "Waiting For Our Turn", character: "Shiho Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/19/Waiting_For_Our_Turn.png/revision/latest/scale-to-width-down/800?cb=20241031081014" },
            Card { id: "meiko_1027", name: "Happy Anniversary!! 2024", character: "MEIKO", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/d/df/Happy_Anniversary%21%21_2024_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20241104150013" },
            Card { id: "shiho_1028", name: "An Autumn Breeze At Sunset", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e6/An_Autumn_Breeze_At_Sunset_T.png/revision/latest/scale-to-width-down/800?cb=20241110030319" },
            Card { id: "shizuku_1029", name: "A Blissful Moment With You", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/54/A_Blissful_Moment_With_You_T.png/revision/latest/scale-to-width-down/800?cb=20241110030520" },
            Card { id: "rin_1030", name: "A Dreamy Mountain Of Grapes", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e9/A_Dreamy_Mountain_Of_Grapes_T.png/revision/latest/scale-to-width-down/800?cb=20241110030621" },
            Card { id: "saki_1031", name: "Visibly & Audibly Asleep", character: "Saki Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Visibly_%26_Audibly_Asleep_T.png/revision/latest/scale-to-width-down/800?cb=20241110061524" },
            Card { id: "tsukasa_1032", name: "Souvenir Excitement", character: "Tsukasa Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fd/Souvenir_Excitement.png/revision/latest/scale-to-width-down/800?cb=20241110061521" },
            Card { id: "akito_1033", name: "Happy Birthday!! 2024", character: "Akito Shinonome", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b7/Happy_Birthday%21%21_2024_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20241111150004" },
            Card { id: "nene_1034", name: "Unwavering Gaze", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3e/Unwavering_Gaze_T.png/revision/latest/scale-to-width-down/800?cb=20241120030819" },
            Card { id: "emu_1035", name: "Dream Study Session?", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Dream_Study_Session%3F_T.png/revision/latest/scale-to-width-down/800?cb=20241120030648" },
            Card { id: "len_1036", name: "Cheers ☆ For ☆ You!", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fc/Cheers_%E2%98%86_For_%E2%98%86_You%21_T.png/revision/latest/scale-to-width-down/800?cb=20241120030648" },
            Card { id: "tsukasa_1037", name: "Lessons With Kikyogumi", character: "Tsukasa Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/03/Lessons_With_Kikyogumi_T.png/revision/latest/scale-to-width-down/800?cb=20241120061502" },
            Card { id: "rui_1038", name: "To The Undersea Show!", character: "Rui Kamishiro", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0d/To_The_Undersea_Show%21.png/revision/latest/scale-to-width-down/800?cb=20241120061536" },
            Card { id: "ena_1039", name: "What Wounds Can't Break", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c9/What_Wounds_Can%27t_Break_T.png/revision/latest/scale-to-width-down/800?cb=20241130030229" },
            Card { id: "mizuki_1040", name: "Cascading Feelings", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0d/Cascading_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20241130030228" },
            Card { id: "meiko_1041", name: "What I Need To Do", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a1/What_I_Need_To_Do_T.png/revision/latest/scale-to-width-down/800?cb=20241130030629" },
            Card { id: "kanade_1042", name: "In The Dark", character: "Kanade Yoisaki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/8/83/In_The_Dark_T.png/revision/latest/scale-to-width-down/800?cb=20241130112125" },
            Card { id: "mafuyu_1043", name: "Delayed Reunion", character: "Mafuyu Asahina", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/07/Delayed_Reunion.png/revision/latest/scale-to-width-down/800?cb=20241130111832" },
            Card { id: "shizuku_1044", name: "Happy Birthday!! 2024", character: "Shizuku Hinomori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/3/39/Happy_Birthday%21%21_2024_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20241205150501" },
            Card { id: "haruka_1048", name: "Pouring My Heart In", character: "Haruka Kiritani", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d3/Pouring_My_Heart_In_T.png/revision/latest/scale-to-width-down/800?cb=20241211060908" },
            Card { id: "airi_1049", name: "One Of The Fans", character: "Airi Momoi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/63/One_Of_The_Fans.png/revision/latest/scale-to-width-down/800?cb=20241211060906" },
            Card { id: "rui_1050", name: "Operation: Meet Santa!", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Operation-_Meet_Santa%21_T.png/revision/latest/scale-to-width-down/800?cb=20241221030147" },
            Card { id: "kohane_1051", name: "Can't Wait For The Show", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/Can%27t_Wait_For_The_Show_T.png/revision/latest/scale-to-width-down/800?cb=20241221030148" },
            Card { id: "luka_1052", name: "Making Lanterns Looks Fun!", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Making_Lanterns_Looks_Fun%21_T.png/revision/latest/scale-to-width-down/800?cb=20241221030148" },
            Card { id: "akito_1053", name: "White-Hot Snowball Fight!", character: "Akito Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4b/White-Hot_Snowball_Fight%21_T.png/revision/latest/scale-to-width-down/800?cb=20241221111417" },
            Card { id: "emu_1054", name: "Building Our Candy Town♪", character: "Emu Otori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c3/Building_Our_Candy_Town%E2%99%AA.png/revision/latest/scale-to-width-down/800?cb=20241221111456" },
            Card { id: "rin_1055", name: "Happy Anniversary!! 2024", character: "Kagamine Rin", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/0/09/Happy_Anniversary%21%21_2024_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20241226150134" },
            Card { id: "len_1056", name: "Happy Anniversary!! 2024", character: "Kagamine Len", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/0/06/Happy_Anniversary%21%21_2024_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20241226150151" },
            Card { id: "haruka_1057", name: "An Idol To Be Proud Of", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e6/An_Idol_To_Be_Proud_Of_T.png/revision/latest/scale-to-width-down/800?cb=20241231030146" },
            Card { id: "an_1058", name: "Those Precious To Me", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/24/Those_Precious_To_Me_T.png/revision/latest/scale-to-width-down/800?cb=20241231030147" },
            Card { id: "akito_1059", name: "Unexpected Farewell Gift", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1c/Unexpected_Farewell_Gift_T.png/revision/latest/scale-to-width-down/800?cb=20241231030101" },
            Card { id: "airi_1060", name: "We're Matching♥", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/91/We%27re_Matching%E2%99%A5_T.png/revision/latest/scale-to-width-down/800?cb=20241231030101" },
            Card { id: "kaito_1061", name: "Natural Juggler!", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c2/Natural_Juggler%21_T.png/revision/latest/scale-to-width-down/800?cb=20241231030059" },
            Card { id: "toya_1062", name: "Taking On A New Challenge", character: "Toya Aoyagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9e/Taking_On_A_New_Challenge_T.png/revision/latest/scale-to-width-down/800?cb=20241231060258" },
            Card { id: "ena_1063", name: "The Year Starts With 25:00", character: "Ena Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/69/The_Year_Starts_With_25-00.png/revision/latest/scale-to-width-down/800?cb=20241231060257" },
            Card { id: "shiho_1064", name: "Happy Birthday!! 2025", character: "Shiho Hinomori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/eb/Happy_Birthday%21%21_2025_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20250107164523" },
            Card { id: "toya_1065", name: "On Foreign Streets", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/69/On_Foreign_Streets_T.png/revision/latest/scale-to-width-down/800?cb=20250111035438" },
            Card { id: "kohane_1066", name: "The Biggest Bite I Can Muster", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f3/The_Biggest_Bite_I_Can_Muster_T.png/revision/latest/scale-to-width-down/800?cb=20250111035437" },
            Card { id: "len_1067", name: "Big-Time Breakfast", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f1/Big-Time_Breakfast_T.png/revision/latest/scale-to-width-down/800?cb=20250111035437" },
            Card { id: "akito_1068", name: "The View From Up Above", character: "Akito Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/3/36/The_View_From_Up_Above_T.png/revision/latest/scale-to-width-down/800?cb=20250111060019" },
            Card { id: "an_1069", name: "The Guy Behind Our Troubles", character: "An Shiraishi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/34/The_Guy_Behind_Our_Troubles.png/revision/latest/scale-to-width-down/800?cb=20250111060017" },
            Card { id: "ichika_1070", name: "Let's Enjoy The Movie!", character: "Ichika Hoshino", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/19/Let%27s_Enjoy_The_Movie%21_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20250117204901" },
            Card { id: "saki_1071", name: "Let's Enjoy The Movie!", character: "Saki Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/72/Let%27s_Enjoy_The_Movie%21_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20250117204905" },
            Card { id: "honami_1072", name: "Let's Enjoy The Movie!", character: "Honami Mochizuki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/92/Let%27s_Enjoy_The_Movie%21_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20250117204905" },
            Card { id: "shiho_1073", name: "Let's Enjoy The Movie!", character: "Shiho Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fa/Let%27s_Enjoy_The_Movie%21_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20250117204906" },
            Card { id: "minori_1074", name: "Let's Enjoy The Movie!", character: "Minori Hanasato", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7f/Let%27s_Enjoy_The_Movie%21_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20250117204905" },
            Card { id: "haruka_1075", name: "Let's Enjoy The Movie!", character: "Haruka Kiritani", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b0/Let%27s_Enjoy_The_Movie%21_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20250117204905" },
            Card { id: "airi_1076", name: "Let's Enjoy The Movie!", character: "Airi Momoi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5b/Let%27s_Enjoy_The_Movie%21_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20250117204906" },
            Card { id: "shizuku_1077", name: "Let's Enjoy The Movie!", character: "Shizuku Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/76/Let%27s_Enjoy_The_Movie%21_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20250117204908" },
            Card { id: "kohane_1078", name: "Let's Enjoy The Movie!", character: "Kohane Azusawa", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b3/Let%27s_Enjoy_The_Movie%21_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20250117204908" },
            Card { id: "an_1079", name: "Let's Enjoy The Movie!", character: "An Shiraishi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a4/Let%27s_Enjoy_The_Movie%21_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20250117204908" },
            Card { id: "akito_1080", name: "Let's Enjoy The Movie!", character: "Akito Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b5/Let%27s_Enjoy_The_Movie%21_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20250117204908" },
            Card { id: "toya_1081", name: "Let's Enjoy The Movie!", character: "Toya Aoyagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0f/Let%27s_Enjoy_The_Movie%21_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20250117204908" },
            Card { id: "tsukasa_1082", name: "Let's Enjoy The Movie!", character: "Tsukasa Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b5/Let%27s_Enjoy_The_Movie%21_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20250117204908" },
            Card { id: "emu_1083", name: "Let's Enjoy The Movie!", character: "Emu Otori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f6/Let%27s_Enjoy_The_Movie%21_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20250117204911" },
            Card { id: "nene_1084", name: "Let's Enjoy The Movie!", character: "Nene Kusanagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Let%27s_Enjoy_The_Movie%21_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20250117204910" },
            Card { id: "rui_1085", name: "Let's Enjoy The Movie!", character: "Rui Kamishiro", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/94/Let%27s_Enjoy_The_Movie%21_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20250117204911" },
            Card { id: "kanade_1086", name: "Let's Enjoy The Movie!", character: "Kanade Yoisaki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/76/Let%27s_Enjoy_The_Movie%21_%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20250117204911" },
            Card { id: "mafuyu_1087", name: "Let's Enjoy The Movie!", character: "Mafuyu Asahina", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5e/Let%27s_Enjoy_The_Movie%21_%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20250117204911" },
            Card { id: "ena_1088", name: "Let's Enjoy The Movie!", character: "Ena Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/82/Let%27s_Enjoy_The_Movie%21_%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20250117204911" },
            Card { id: "mizuki_1089", name: "Let's Enjoy The Movie!", character: "Mizuki Akiyama", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c3/Let%27s_Enjoy_The_Movie%21_%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20250117204914" },
            Card { id: "miku_1090", name: "Let's Enjoy The Movie!", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/19/Let%27s_Enjoy_The_Movie%21_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20250117204930" },
            Card { id: "rin_1091", name: "Let's Enjoy The Movie!", character: "Kagamine Rin", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/83/Let%27s_Enjoy_The_Movie%21_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20250117204914" },
            Card { id: "len_1092", name: "Let's Enjoy The Movie!", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/91/Let%27s_Enjoy_The_Movie%21_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20250117204913" },
            Card { id: "luka_1093", name: "Let's Enjoy The Movie!", character: "Megurine Luka", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0c/Let%27s_Enjoy_The_Movie%21_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20250117204914" },
            Card { id: "meiko_1094", name: "Let's Enjoy The Movie!", character: "MEIKO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/dd/Let%27s_Enjoy_The_Movie%21_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20250117204914" },
            Card { id: "kaito_1095", name: "Let's Enjoy The Movie!", character: "KAITO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5f/Let%27s_Enjoy_The_Movie%21_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20250117204914" },
            Card { id: "miku_1096", name: "From The Window SEKAI", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2b/From_The_Window_SEKAI_T.png/revision/latest/scale-to-width-down/800?cb=20250208154914" },
            Card { id: "kanade_1097", name: "The Stranger In The Mirror", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/dc/The_Stranger_In_The_Mirror_T.png/revision/latest/scale-to-width-down/800?cb=20250121030256" },
            Card { id: "saki_1098", name: "Appreciation Overflow!", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f4/Appreciation_Overflow%21_T.png/revision/latest/scale-to-width-down/800?cb=20250121030257" },
            Card { id: "rin_1099", name: "Dressing Up Is Hard", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/96/Dressing_Up_Is_Hard_T.png/revision/latest/scale-to-width-down/800?cb=20250121030257" },
            Card { id: "kohane_1100", name: "American Style?", character: "Kohane Azusawa", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/57/American_Style%3F_T.png/revision/latest/scale-to-width-down/800?cb=20250121060022" },
            Card { id: "ichika_1101", name: "A Picture Of Radiance", character: "Ichika Hoshino", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/32/A_Picture_Of_Radiance.png/revision/latest/scale-to-width-down/800?cb=20250121060017" },
            Card { id: "mafuyu_1102", name: "Happy Birthday!! 2025", character: "Mafuyu Asahina", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/9/90/Happy_Birthday%21%21_2025_%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20250126150006" },
            Card { id: "luka_1103", name: "Happy Anniversary!! 2025", character: "Megurine Luka", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ed/Happy_Anniversary%21%21_2025_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20250129150033" },
            Card { id: "shizuku_1104", name: "Enamored Of Flower Stitches", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cf/Enamored_Of_Flower_Stitches_T.png/revision/latest/scale-to-width-down/800?cb=20250131030350" },
            Card { id: "mafuyu_1105", name: "In A Silent Library", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bf/In_A_Silent_Library_T.png/revision/latest/scale-to-width-down/800?cb=20250131030349" },
            Card { id: "len_1106", name: "Sending An Extra Special Heart", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/64/Sending_An_Extra_Special_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20250131030350" },
            Card { id: "mizuki_1107", name: "Embroidery Enjoyment", character: "Mizuki Akiyama", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d8/Embroidery_Enjoyment_T.png/revision/latest/scale-to-width-down/800?cb=20250131060134" },
            Card { id: "haruka_1108", name: "MORE MORE HOUSE Surprise", character: "Haruka Kiritani", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3c/MORE_MORE_HOUSE_Surprise.png/revision/latest/scale-to-width-down/800?cb=20250131060048" },
            Card { id: "kanade_1109", name: "Happy Birthday!! 2025", character: "Kanade Yoisaki", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4d/Happy_Birthday%21%21_2025_%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20250209154738" },
            Card { id: "haruka_1110", name: "Reality Hits Hard", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ae/Reality_Hits_Hard_T.png/revision/latest/scale-to-width-down/800?cb=20250210030020" },
            Card { id: "minori_1111", name: "Game Face At The Meeting!", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cb/Game_Face_At_The_Meeting%21_T.png/revision/latest/scale-to-width-down/800?cb=20250210030025" },
            Card { id: "luka_1112", name: "Accept Your Regrets", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/65/Accept_Your_Regrets_T.png/revision/latest/scale-to-width-down/800?cb=20250210030026" },
            Card { id: "shizuku_1113", name: "Trial Skin Care Routine", character: "Shizuku Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d2/Trial_Skin_Care_Routine_T.png/revision/latest/scale-to-width-down/800?cb=20250210062454" },
            Card { id: "airi_1114", name: "Cooking Stream Prep", character: "Airi Momoi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7f/Cooking_Stream_Prep.png/revision/latest/scale-to-width-down/800?cb=20250210062334" },
            Card { id: "akito_1115", name: "Two Hearts' Resonant Roar", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/99/Two_Hearts%27_Resonant_Roar_T.png/revision/latest/scale-to-width-down/800?cb=20250215060037" },
            Card { id: "toya_1116", name: "Wielding Our Weapons", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a5/Wielding_Our_Weapons_T.png/revision/latest/scale-to-width-down/800?cb=20250215060037" },
            Card { id: "tsukasa_1117", name: "Shining Stars Onstage", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b1/Shining_Stars_Onstage_T.png/revision/latest/scale-to-width-down/800?cb=20250215060039" },
            Card { id: "rui_1118", name: "Magic and Science Combined", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/69/Magic_and_Science_Combined_T.png/revision/latest/scale-to-width-down/800?cb=20250215060044" },
            Card { id: "len_1119", name: "Energetic Idol", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5e/Energetic_Idol.png/revision/latest/scale-to-width-down/800?cb=20250215060403" },
            Card { id: "kaito_1120", name: "Dashing Idol", character: "KAITO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/99/Dashing_Idol.png/revision/latest/scale-to-width-down/800?cb=20250215060405" },
            Card { id: "kaito_1121", name: "Happy Anniversary!! 2025", character: "KAITO", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4a/Happy_Anniversary%21%21_2025_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20250216153336" },
            Card { id: "honami_1122", name: "Turning Cherished Pages", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/77/Turning_Cherished_Pages_T.png/revision/latest/scale-to-width-down/800?cb=20250220030348" },
            Card { id: "nene_1123", name: "A Tail On Screen", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ab/A_Tail_On_Screen_T.png/revision/latest/scale-to-width-down/800?cb=20250220030344" },
            Card { id: "meiko_1124", name: "Wink, I Was Never Here!", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/Wink%2C_I_Was_Never_Here%21_T.png/revision/latest/scale-to-width-down/800?cb=20250220030346" },
            Card { id: "ichika_1125", name: "A Direct Compliment", character: "Ichika Hoshino", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7d/A_Direct_Compliment_T.png/revision/latest/scale-to-width-down/800?cb=20250220060031" },
            Card { id: "rui_1126", name: "A Director's Meticulous Magic", character: "Rui Kamishiro", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/de/A_Director%27s_Meticulous_Magic.png/revision/latest/scale-to-width-down/800?cb=20250220060029" },
            Card { id: "saki_1127", name: "Hard-Knock Meeting", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cd/Hard-Knock_Meeting_T.png/revision/latest/scale-to-width-down/800?cb=20250228030039" },
            Card { id: "emu_1128", name: "Helping You Show Thanks", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bd/Helping_You_Show_Thanks_T.png/revision/latest/scale-to-width-down/800?cb=20250228030041" },
            Card { id: "rin_1129", name: "No Head Pats, Thank You!", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/52/No_Head_Pats%2C_Thank_You%21_T.png/revision/latest/scale-to-width-down/800?cb=20250228030043" },
            Card { id: "shiho_1130", name: "Hugs Of Friendship♪", character: "Shiho Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c8/Hugs_Of_Friendship%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20250228060035" },
            Card { id: "meiko_1131", name: "A Clever Idea", character: "MEIKO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/10/A_Clever_Idea.png/revision/latest/scale-to-width-down/800?cb=20250228060029" },
            Card { id: "kohane_1132", name: "Happy Birthday!! 2025", character: "Kohane Azusawa", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ef/Happy_Birthday%21%21_2025_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20250301150608" },
            Card { id: "tsukasa_1133", name: "From One Hero To Another", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/00/From_One_Hero_To_Another_T.png/revision/latest/scale-to-width-down/800?cb=20250310030033" },
            Card { id: "airi_1134", name: "Cat Sister Mischief!", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3d/Cat_Sister_Mischief%21_T.png/revision/latest/scale-to-width-down/800?cb=20250310030034" },
            Card { id: "mizuki_1135", name: "Peace And Donuts!", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4d/Peace_And_Donuts%21_T.png/revision/latest/scale-to-width-down/800?cb=20250310030035" },
            Card { id: "nene_1136", name: "Trying On Cuteness", character: "Nene Kusanagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f0/Trying_On_Cuteness_T.png/revision/latest/scale-to-width-down/800?cb=20250310060016" },
            Card { id: "minori_1137", name: "Can We Be Friends?", character: "Minori Hanasato", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Can_We_Be_Friends%3F.png/revision/latest/scale-to-width-down/800?cb=20250310060014" },
            Card { id: "airi_1138", name: "Happy Birthday!! 2025", character: "Airi Momoi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/7/70/Happy_Birthday%21%21_2025_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20250318150009" },
            Card { id: "kanade_1139", name: "Unformed Sound", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/18/Unformed_Sound_T.png/revision/latest/scale-to-width-down/800?cb=20250320030026" },
            Card { id: "mafuyu_1140", name: "Desolate Kitchen", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/15/Desolate_Kitchen_T.png/revision/latest/scale-to-width-down/800?cb=20250320030054" },
            Card { id: "ena_1141", name: "A Bag Full Of Care", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f7/A_Bag_Full_Of_Care_T.png/revision/latest/scale-to-width-down/800?cb=20250320030122" },
            Card { id: "rin_1142", name: "Unheard Voice", character: "Kagamine Rin", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8d/Unheard_Voice_T.png/revision/latest/scale-to-width-down/800?cb=20250320060016" },
            Card { id: "mizuki_1143", name: "A Party With Everyone", character: "Mizuki Akiyama", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/07/A_Party_With_Everyone.png/revision/latest/scale-to-width-down/800?cb=20250320060013" },
            Card { id: "honami_1144", name: "My Past Selves", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ae/My_Past_Selves_T.png/revision/latest/scale-to-width-down/800?cb=20250330080830" },
            Card { id: "luka_1145", name: "Feelings From Each SEKAI", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6c/Feelings_From_Each_SEKAI_T.png/revision/latest/scale-to-width-down/800?cb=20250330080939" },
            Card { id: "shiho_1146", name: "Go With The Flow", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/79/Go_With_The_Flow_T.png/revision/latest/scale-to-width-down/800?cb=20250330081044" },
            Card { id: "ichika_1147", name: "My All In This Sound", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4f/My_All_In_This_Sound_T.png/revision/latest/scale-to-width-down/800?cb=20250330081142" },
            Card { id: "miku_1148", name: "Wrapped Up In Your Emotions", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/af/Wrapped_Up_In_Your_Emotions_T.png/revision/latest/scale-to-width-down/800?cb=20250330081518" },
            Card { id: "saki_1149", name: "Fun Like A Dream", character: "Saki Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c4/Fun_Like_A_Dream_T.png/revision/latest/scale-to-width-down/800?cb=20250330081348" },
            Card { id: "rin_1150", name: "A Reassuring Spell", character: "Kagamine Rin", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0b/A_Reassuring_Spell.png/revision/latest/scale-to-width-down/800?cb=20250330081409" },
            Card { id: "kohane_1151", name: "Smile Hued By Dusk", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c2/Smile_Hued_By_Dusk_T.png/revision/latest/scale-to-width-down/800?cb=20250408030453" },
            Card { id: "an_1152", name: "Acknowledging That Pain", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/65/Acknowledging_That_Pain_T.png/revision/latest/scale-to-width-down/800?cb=20250408030505" },
            Card { id: "akito_1152", name: "Words I Never Thought I'd Hear", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bc/Words_I_Never_Thought_I%27d_Hear_T.png/revision/latest/scale-to-width-down/800?cb=20250408030517" },
            Card { id: "toya_1154", name: "Tracing Brilliant Memories", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/57/Tracing_Brilliant_Memories_T.png/revision/latest/scale-to-width-down/800?cb=20250408030455" },
            Card { id: "minori_1155", name: "Happy Birthday!! 2025", character: "Minori Hanasato", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Happy_Birthday%21%21_2025_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20250413150129" },
            Card { id: "emu_1156", name: "Clear-Eyed To The Future", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/de/Clear-Eyed_To_The_Future_T.png/revision/latest/scale-to-width-down/800?cb=20250422030204" },
            Card { id: "nene_1157", name: "Feeling In Each Step", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/99/Feeling_In_Each_Step_T.png/revision/latest/scale-to-width-down/800?cb=20250422030208" },
            Card { id: "kaito_1158", name: "A Reassuring Smile", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c4/A_Reassuring_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20250422030210" },
            Card { id: "rui_1159", name: "Illegal Veggie Dumping", character: "Rui Kamishiro", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e5/Illegal_Veggie_Dumping_T.png/revision/latest/scale-to-width-down/800?cb=20250422060114" },
            Card { id: "tsukasa_1160", name: "Arresting Poise", character: "Tsukasa Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ad/Arresting_Poise.png/revision/latest/scale-to-width-down/800?cb=20250422060111" },
            Card { id: "ena_1161", name: "Happy Birthday!! 2025", character: "Ena Shinonome", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/8/88/Happy_Birthday%21%21_2025_%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20250429150013" },
            Card { id: "mafuyu_1162", name: "A Period Of Warmth", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d2/A_Period_Of_Warmth_T.png/revision/latest/scale-to-width-down/800?cb=20250430030403" },
            Card { id: "kanade_1163", name: "Vacant Room", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/27/Vacant_Room_T.png/revision/latest/scale-to-width-down/800?cb=20250430030401" },
            Card { id: "len_1164", name: "In Her Time Of Need", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/da/In_Her_Time_Of_Need_T.png/revision/latest/scale-to-width-down/800?cb=20250430030403" },
            Card { id: "mizuki_1165", name: "To Be There With You", character: "Mizuki Akiyama", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ed/To_Be_There_With_You_T.png/revision/latest/scale-to-width-down/800?cb=20250430111246" },
            Card { id: "ena_1166", name: "Matching Bracelets", character: "Ena Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4a/Matching_Bracelets.png/revision/latest/scale-to-width-down/800?cb=20250430111224" },
            Card { id: "miku_1167", name: "Intersecting Worlds", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/dd/Intersecting_Worlds.png/revision/latest/scale-to-width-down/800?cb=20260509191513" },
            Card { id: "saki_1168", name: "Happy Birthday!! 2025", character: "Saki Tenma", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e8/Happy_Birthday%21%21_2025_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20250508150430" },
            Card { id: "tsukasa_1169", name: "Unwavering Resolve", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Unwavering_Resolve_T.png/revision/latest/scale-to-width-down/800?cb=20250509030334" },
            Card { id: "emu_1170", name: "At A Stage Full Of Smiles", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/47/At_A_Stage_Full_Of_Smiles_T.png/revision/latest/scale-to-width-down/800?cb=20250509030334" },
            Card { id: "nene_1171", name: "I Can't Rest", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b2/I_Can%27t_Rest_T.png/revision/latest/scale-to-width-down/800?cb=20250509030335" },
            Card { id: "rui_1172", name: "A Step Closer To My Dream", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/27/A_Step_Closer_To_My_Dream_T.png/revision/latest/scale-to-width-down/800?cb=20250509030340" },
            Card { id: "tsukasa_1173", name: "Happy Birthday!! 2025", character: "Tsukasa Tenma", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5e/Happy_Birthday%21%21_2025_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20250516150034" },
            Card { id: "airi_1174", name: "It Wasn't Enough", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/65/It_Wasn%27t_Enough_T.png/revision/latest/scale-to-width-down/800?cb=20250523030148" },
            Card { id: "minori_1175", name: "Debrief Assistance", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a1/Debrief_Assistance_T.png/revision/latest/scale-to-width-down/800?cb=20250523030216" },
            Card { id: "meiko_1176", name: "MORE MORE Training!", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7f/MORE_MORE_Training%21_T.png/revision/latest/scale-to-width-down/800?cb=20250523030240" },
            Card { id: "haruka_1177", name: "Producer Studies", character: "Haruka Kiritani", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6b/Producer_Studies_T.png/revision/latest/scale-to-width-down/800?cb=20250523060042" },
            Card { id: "shizuku_1178", name: "Calm For The Hard Workers", character: "Shizuku Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7f/Calm_For_The_Hard_Workers.png/revision/latest/scale-to-width-down/800?cb=20250523060040" },
            Card { id: "toya_1179", name: "Happy Birthday!! 2025", character: "Toya Aoyagi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Happy_Birthday%21%21_2025_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20250524150009" },
            Card { id: "kohane_1180", name: "Lasting Heat", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4f/Lasting_Heat_T.png/revision/latest/scale-to-width-down/800?cb=20250531030123" },
            Card { id: "toya_1181", name: "Delicious Cultural Exposure", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/ba/Delicious_Cultural_Exposure_T.png/revision/latest/scale-to-width-down/800?cb=20250531030123" },
            Card { id: "miku_1182", name: "An Imminent Threat", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/96/An_Imminent_Threat_T.png/revision/latest/scale-to-width-down/800?cb=20250531030124" },
            Card { id: "akito_1182", name: "The World In My Eyes", character: "Akito Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e8/The_World_In_My_Eyes_T.png/revision/latest/scale-to-width-down/800?cb=20250531060049" },
            Card { id: "an_1184", name: "Excited & Anxious", character: "An Shiraishi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a7/Excited_%26_Anxious.png/revision/latest/scale-to-width-down/800?cb=20250531060124" },
            Card { id: "kanade_1185", name: "Between Classes", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/73/Between_Classes_T.png/revision/latest/scale-to-width-down/800?cb=20250609030223" },
            Card { id: "mafuyu_1186", name: "A Pair Of Smiles", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/72/A_Pair_Of_Smiles_T.png/revision/latest/scale-to-width-down/800?cb=20250609030222" },
            Card { id: "ena_1187", name: "You Never Fail", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d6/You_Never_Fail_T.png/revision/latest/scale-to-width-down/800?cb=20250609030223" },
            Card { id: "mizuki_1188", name: "Cuteness For You", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0a/Cuteness_For_You_T.png/revision/latest/scale-to-width-down/800?cb=20250609030226" },
            Card { id: "ichika_1189", name: "Unformed Feelings", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/64/Unformed_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20250623030152" },
            Card { id: "saki_1190", name: "The Ace!", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/29/The_Ace%21_T.png/revision/latest/scale-to-width-down/800?cb=20250623030149" },
            Card { id: "honami_1191", name: "Daydreams For The Future", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/16/Daydreams_For_The_Future_T.png/revision/latest/scale-to-width-down/800?cb=20250623030152" },
            Card { id: "shiho_1192", name: "Chatting With The Band", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/54/Chatting_With_The_Band_T.png/revision/latest/scale-to-width-down/800?cb=20250623030153" },
            Card { id: "rui_1193", name: "Happy Birthday!! 2025", character: "Rui Kamishiro", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/eb/Happy_Birthday%21%21_2025_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20250623150053" },
            Card { id: "ena_1194", name: "That Drawing, Together", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/06/That_Drawing%2C_Together_T.png/revision/latest/scale-to-width-down/800?cb=20250707030154" },
            Card { id: "kaito_1195", name: "The Ones Close To Me", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/98/The_Ones_Close_To_Me_T.png/revision/latest/scale-to-width-down/800?cb=20250707030153" },
            Card { id: "rui_1196", name: "How Far I Have To Go", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/39/How_Far_I_Have_To_Go_T.png/revision/latest/scale-to-width-down/800?cb=20250707030154" },
            Card { id: "tsukasa_1197", name: "Taking The Stage", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7b/Taking_The_Stage_T.png/revision/latest/scale-to-width-down/800?cb=20250707030200" },
            Card { id: "nene_1198", name: "Getting You Snacks", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/01/Getting_You_Snacks_T.png/revision/latest/scale-to-width-down/800?cb=20250707030203" },
            Card { id: "luka_1199", name: "Gentle Wake-Up Call", character: "Megurine Luka", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a1/Gentle_Wake-Up_Call_T.png/revision/latest/scale-to-width-down/800?cb=20250707060008" },
            Card { id: "emu_1200", name: "Eyes On Other Troupes", character: "Emu Otori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/83/Eyes_On_Other_Troupes.png/revision/latest/scale-to-width-down/800?cb=20250707060002" },
            Card { id: "honami_1201", name: "Noise Gives Way To Silence", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ac/Noise_Gives_Way_To_Silence_T.png/revision/latest/scale-to-width-down/800?cb=20250715030347" },
            Card { id: "ichika_1202", name: "We're With You", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f5/We%27re_With_You_T.png/revision/latest/scale-to-width-down/800?cb=20250715030348" },
            Card { id: "rin_1203", name: "Bringing The Fun And Games♪", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0c/Bringing_The_Fun_And_Games%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20250715030349" },
            Card { id: "shiho_1204", name: "The Moment I Rise", character: "Shiho Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f7/The_Moment_I_Rise_T.png/revision/latest/scale-to-width-down/800?cb=20250715060203" },
            Card { id: "meiko_1205", name: "Heat's My Game", character: "MEIKO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c6/Heat%27s_My_Game.png/revision/latest/scale-to-width-down/800?cb=20250715060158" },
            Card { id: "nene_1206", name: "Happy Birthday!! 2025", character: "Nene Kusanagi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c6/Happy_Birthday%21%21_2025_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20250719150017" },
            Card { id: "minori_1207", name: "Sharing My Honest Feelings", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Sharing_My_Honest_Feelings_T.png/revision/latest/scale-to-width-down/800?cb=20250723031204" },
            Card { id: "haruka_1208", name: "Fantastic Training Room!", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bb/Fantastic_Training_Room%21_T.png/revision/latest/scale-to-width-down/800?cb=20250723040429" },
            Card { id: "shizuku_1209", name: "A Comforting Breakfast", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/71/A_Comforting_Breakfast_T.png/revision/latest/scale-to-width-down/800?cb=20250723040604" },
            Card { id: "airi_1210", name: "Airi's Beauty Salon", character: "Airi Momoi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0e/Airi%27s_Beauty_Salon_T.png/revision/latest/scale-to-width-down/800?cb=20250723062759" },
            Card { id: "kaito_1211", name: "Idol Fan In SEKAI", character: "KAITO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d7/Idol_Fan_In_SEKAI.png/revision/latest/scale-to-width-down/800?cb=20250723062810" },
            Card { id: "an_1212", name: "Happy Birthday!! 2025", character: "An Shiraishi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/8/83/Happy_Birthday%21%21_2025_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20250725194454" },
            Card { id: "an_1213", name: "Waving With A Smile", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/91/Waving_With_A_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20250731030103" },
            Card { id: "toya_1214", name: "The Best Souvenirs!", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/97/The_Best_Souvenirs%21_T.png/revision/latest/scale-to-width-down/800?cb=20250731030059" },
            Card { id: "luka_1215", name: "Between You And Me", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fc/Between_You_And_Me_T.png/revision/latest/scale-to-width-down/800?cb=20250731030102" },
            Card { id: "kohane_1216", name: "To Future Me", character: "Kohane Azusawa", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/59/To_Future_Me_T.png/revision/latest/scale-to-width-down/800?cb=20250731102510" },
            Card { id: "akito_1217", name: "Return To Regular Life", character: "Akito Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3c/Return_To_Regular_Life.png/revision/latest/scale-to-width-down/800?cb=20250731102507" },
            Card { id: "minori_1218", name: "A Dream Lost In The Crowds", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0d/A_Dream_Lost_In_The_Crowds_T.png/revision/latest/scale-to-width-down/800?cb=20250808032731" },
            Card { id: "haruka_1219", name: "Brought Together", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Brought_Together_T.png/revision/latest/scale-to-width-down/800?cb=20250808032730" },
            Card { id: "airi_1220", name: "Special Collab Stream!", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/ab/Special_Collab_Stream%21_T.png/revision/latest/scale-to-width-down/800?cb=20250808032732" },
            Card { id: "shizuku_1221", name: "Giving The Perfect Smile", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b9/Giving_The_Perfect_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20250808032733" },
            Card { id: "ichika_1222", name: "Happy Birthday!! 2025", character: "Ichika Hoshino", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2c/Happy_Birthday%21%21_2025_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20260818061924" },
            Card { id: "mizuki_1223", name: "Designing My Own Tomorrow", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/50/Designing_My_Own_Tomorrow_T.png/revision/latest/scale-to-width-down/800?cb=20250822030016" },
            Card { id: "ena_1224", name: "An Overwhelming Welcome!", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/27/An_Overwhelming_Welcome%21_T.png/revision/latest/scale-to-width-down/800?cb=20250822030019" },
            Card { id: "len_1225", name: "Sharing Deliciousness", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4a/Sharing_Deliciousness_T.png/revision/latest/scale-to-width-down/800?cb=20250822030019" },
            Card { id: "kanade_1226", name: "Clothes That Catch My Eye?", character: "Kanade Yoisaki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/4/41/Clothes_That_Catch_My_Eye%3F_T.png/revision/latest/scale-to-width-down/800?cb=20250822060100" },
            Card { id: "mafuyu_1227", name: "Finding A Way To Repay", character: "Mafuyu Asahina", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a3/Finding_A_Way_To_Repay.png/revision/latest/scale-to-width-down/800?cb=20250822060051" },
            Card { id: "mizuki_1228", name: "Happy Birthday!! 2025", character: "Mizuki Akiyama", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Happy_Birthday%21%21_2025_%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20250826153012" },
            Card { id: "tsukasa_1229", name: "Sinking Into Despair", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/11/Sinking_Into_Despair_T.png/revision/latest/scale-to-width-down/800?cb=20250830030227" },
            Card { id: "emu_1230", name: "Smiling Fairy", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/90/Smiling_Fairy_T.png/revision/latest/scale-to-width-down/800?cb=20250830030228" },
            Card { id: "rui_1231", name: "Passionate Prop Making", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/39/Passionate_Prop_Making_T.png/revision/latest/scale-to-width-down/800?cb=20250830030229" },
            Card { id: "miku_1232", name: "So Hoppy To See You!", character: "Hatsune Miku", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d7/So_Hoppy_To_See_You%21_T.png/revision/latest/scale-to-width-down/800?cb=20250830070650" },
            Card { id: "nene_1233", name: "Little Princess", character: "Nene Kusanagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/Little_Princess.png/revision/latest/scale-to-width-down/800?cb=20250830070539" },
            Card { id: "miku_1234", name: "Happy Anniversary!! 2025", character: "Hatsune Miku", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ea/Happy_Anniversary%21%21_2025_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20250830150323" },
            Card { id: "miku_1235", name: "A Precious Promise", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b4/A_Precious_Promise_T.png/revision/latest/scale-to-width-down/800?cb=20250906030314" },
            Card { id: "rin_1236", name: "Merry-Go-Round Merriment!", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9d/Merry-Go-Round_Merriment%21_T.png/revision/latest/scale-to-width-down/800?cb=20250906030322" },
            Card { id: "len_1237", name: "Arms Laden With Snacks", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1d/Arms_Laden_With_Snacks_T.png/revision/latest/scale-to-width-down/800?cb=20250906030319" },
            Card { id: "luka_1239", name: "An Exhilarating Stage!", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cc/An_Exhilarating_Stage%21_T.png/revision/latest/scale-to-width-down/800?cb=20250906030332" },
            Card { id: "meiko_1239", name: "Feasting Like A Queen!", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/67/Feasting_Like_A_Queen%21_T.png/revision/latest/scale-to-width-down/800?cb=20250906030333" },
            Card { id: "kaito_1240", name: "At The Mercy Of The Mysterious", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1b/At_The_Mercy_Of_The_Mysterious_T.png/revision/latest/scale-to-width-down/800?cb=20250906030333" },
            Card { id: "emu_1241", name: "Happy Birthday!! 2025", character: "Emu Otori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/3/32/Happy_Birthday%21%21_2025_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20250908165852" },
            Card { id: "miku_1242", name: "A Guiding Song", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8f/A_Guiding_Song_T.png/revision/latest/scale-to-width-down/800?cb=20250919040320" },
            Card { id: "shiho_1243", name: "Looking Up At The Stars", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/09/Looking_Up_At_The_Stars_T.png/revision/latest/scale-to-width-down/800?cb=20250919040356" },
            Card { id: "kohane_1244", name: "A Sweet Moment", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2c/A_Sweet_Moment_T.png/revision/latest/scale-to-width-down/800?cb=20250919040523" },
            Card { id: "nene_1244", name: "Super Special Practice Session!", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/66/Super_Special_Practice_Session%21_T.png/revision/latest/scale-to-width-down/800?cb=20250919040553" },
            Card { id: "meiko_1246", name: "Featuring Ichigotchi", character: "MEIKO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4d/Featuring_Ichigotchi.png/revision/latest/scale-to-width-down/800?cb=20250919044044" },
            Card { id: "honami_1247", name: "Featuring Ringotchi", character: "Honami Mochizuki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a6/Featuring_Ringotchi.png/revision/latest/scale-to-width-down/800?cb=20250919044045" },
            Card { id: "shizuku_1248", name: "Featuring Furawatchi", character: "Shizuku Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/46/Featuring_Furawatchi.png/revision/latest/scale-to-width-down/800?cb=20250919044154" },
            Card { id: "an_1249", name: "Featuring Melodytchi", character: "An Shiraishi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1e/Featuring_Melodytchi.png/revision/latest/scale-to-width-down/800?cb=20250919044156" },
            Card { id: "rui_1250", name: "Featuring Gozarutchi", character: "Rui Kamishiro", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/35/Featuring_Gozarutchi.png/revision/latest/scale-to-width-down/800?cb=20250919044156" },
            Card { id: "mizuki_1251", name: "Featuring Lovelitchi", character: "Mizuki Akiyama", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5c/Featuring_Lovelitchi.png/revision/latest/scale-to-width-down/800?cb=20250919044210" },
            Card { id: "minori_1252", name: "A Dazzling Idol!", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e2/A_Dazzling_Idol%21_T.png/revision/latest/scale-to-width-down/800?cb=20250930030051" },
            Card { id: "akito_1253", name: "Unfaltering Footsteps", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Unfaltering_Footsteps_T.png/revision/latest/scale-to-width-down/800?cb=20250930030100" },
            Card { id: "an_1254", name: "Savoring This Moment", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/af/Savoring_This_Moment_T.png/revision/latest/scale-to-width-down/800?cb=20250930030029" },
            Card { id: "saki_1255", name: "Lucky Ice Cream!", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/26/Lucky_Ice_Cream%21_T.png/revision/latest/scale-to-width-down/800?cb=20250930030104" },
            Card { id: "haruka_1256", name: "Fired Up In The Wings", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cb/Fired_Up_In_The_Wings_T.png/revision/latest/scale-to-width-down/800?cb=20250930030041" },
            Card { id: "mizuki_1257", name: "Big Smile Live On Camera!", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c3/Big_Smile_Live_On_Camera%21_T.png/revision/latest/scale-to-width-down/800?cb=20250930030059" },
            Card { id: "miku_1259", name: "Time For A Break", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d3/Time_For_A_Break.png/revision/latest/scale-to-width-down/800?cb=20250930060006" },
            Card { id: "haruka_1260", name: "Happy Birthday!! 2025", character: "Haruka Kiritani", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b1/Happy_Birthday%21%21_2025_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20250930191615" },
            Card { id: "ichika_1261", name: "Waking To A Shock", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/50/Waking_To_A_Shock_T.png/revision/latest/scale-to-width-down/800?cb=20251011030023" },
            Card { id: "honami_1262", name: "How Does It Taste?", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d9/How_Does_It_Taste%3F_T.png/revision/latest/scale-to-width-down/800?cb=20251011030025" },
            Card { id: "shiho_1263", name: "Daily Routine", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/de/Daily_Routine_T.png/revision/latest/scale-to-width-down/800?cb=20251011030025" },
            Card { id: "meiko_1264", name: "Sensing A Depth Of Feeling", character: "MEIKO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f7/Sensing_A_Depth_Of_Feeling_T.png/revision/latest/scale-to-width-down/800?cb=20251011060023" },
            Card { id: "saki_1265", name: "Picking Up On Feelings!", character: "Saki Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/98/Picking_Up_On_Feelings%21.png/revision/latest/scale-to-width-down/800?cb=20251011060015" },
            Card { id: "shizuku_1266", name: "A Familiar Scene", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0b/A_Familiar_Scene_T.png/revision/latest/scale-to-width-down/800?cb=20251021030959" },
            Card { id: "airi_1267", name: "A Chilling Prank!", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9b/A_Chilling_Prank%21_T.png/revision/latest/scale-to-width-down/800?cb=20251021031004" },
            Card { id: "meiko_1268", name: "A Special Cheer!", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/10/A_Special_Cheer%21_T.png/revision/latest/scale-to-width-down/800?cb=20251021031003" },
            Card { id: "minori_1269", name: "All-Out Training!", character: "Minori Hanasato", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7e/All-Out_Training%21_T.png/revision/latest/scale-to-width-down/800?cb=20251021060014" },
            Card { id: "haruka_1270", name: "Joint Warm-Up", character: "Haruka Kiritani", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Joint_Warm-Up.png/revision/latest/scale-to-width-down/800?cb=20251021060012" },
            Card { id: "honami_1271", name: "Happy Birthday!! 2025", character: "Honami Mochizuki", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a6/Happy_Birthday%21%21_2025_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20251022222514" },
            Card { id: "ena_1272", name: "Breaking Free Of My Limits", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/58/Breaking_Free_Of_My_Limits_T.png/revision/latest/scale-to-width-down/800?cb=20251031030419" },
            Card { id: "kanade_1273", name: "Unique Perspective", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/da/Unique_Perspective_T.png/revision/latest/scale-to-width-down/800?cb=20251031030421" },
            Card { id: "kaito_1274", name: "Witness To Unwavering Individuality", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Witness_To_Unwavering_Individuality_T.png/revision/latest/scale-to-width-down/800?cb=20251031030421" },
            Card { id: "miku_1275", name: "Repayment In Ice Cream", character: "Hatsune Miku", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e0/Repayment_In_Ice_Cream_T.png/revision/latest/scale-to-width-down/800?cb=20251031095603" },
            Card { id: "mafuyu_1276", name: "Responding To An All-Nighter", character: "Mafuyu Asahina", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4e/Responding_To_An_All-Nighter.png/revision/latest/scale-to-width-down/800?cb=20251031095513" },
            Card { id: "meiko_1277", name: "Happy Anniversary!! 2025", character: "MEIKO", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/c/ca/Happy_Anniversary%21%21_2025_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20251101183643" },
            Card { id: "akito_1278", name: "Happy Birthday!! 2025", character: "Akito Shinonome", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0b/Happy_Birthday%21%21_2025_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20251107150459" },
            Card { id: "nene_1279", name: "The Flower Blooms", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9e/The_Flower_Blooms_T.png/revision/latest/scale-to-width-down/800?cb=20251110030032" },
            Card { id: "emu_1280", name: "Happy Happy Hostess", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a2/Happy_Happy_Hostess_T.png/revision/latest/scale-to-width-down/800?cb=20251110030035" },
            Card { id: "rin_1281", name: "A Little Guardian", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/06/A_Little_Guardian_T.png/revision/latest/scale-to-width-down/800?cb=20251110030035" },
            Card { id: "tsukasa_1282", name: "To Help A Friend", character: "Tsukasa Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6a/To_Help_A_Friend_T.png/revision/latest/scale-to-width-down/800?cb=20251110060043" },
            Card { id: "rui_1283", name: "A Flood Of Ideas", character: "Rui Kamishiro", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d8/A_Flood_Of_Ideas.png/revision/latest/scale-to-width-down/800?cb=20251110060042" },
            Card { id: "akito_1284", name: "Wielding My Arsenal", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d2/Wielding_My_Arsenal_T.png/revision/latest/scale-to-width-down/800?cb=20261028184133" },
            Card { id: "kohane_1285", name: "Diligent Preparations", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f7/Diligent_Preparations_T.png/revision/latest/scale-to-width-down/800?cb=20261028185540" },
            Card { id: "an_1286", name: "Calling For Advice", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/13/Calling_For_Advice_T.png/revision/latest/scale-to-width-down/800?cb=20261028190331" },
            Card { id: "len_1287", name: "A Cheer And A Grin", character: "Kagamine Len", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d0/A_Cheer_And_A_Grin_T.png/revision/latest/scale-to-width-down/800?cb=20251120060034" },
            Card { id: "toya_1288", name: "His Faith In Me", character: "Toya Aoyagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/2/20/His_Faith_In_Me.png/revision/latest/scale-to-width-down/800?cb=20251120060025" },
            Card { id: "saki_1289", name: "Truth Lost To The Wind", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/aa/Truth_Lost_To_The_Wind_T.png/revision/latest/scale-to-width-down/800?cb=20251130030029" },
            Card { id: "ichika_1290", name: "Words We Weave For You", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Words_We_Weave_For_You_T.png/revision/latest/scale-to-width-down/800?cb=20251130030027" },
            Card { id: "honami_1291", name: "Walking An Oblivious Troublemaker", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ed/Walking_An_Oblivious_Troublemaker_T.png/revision/latest/scale-to-width-down/800?cb=20251130030028" },
            Card { id: "luka_1292", name: "With You While You Doubt", character: "Megurine Luka", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3c/With_You_While_You_Doubt_T.png/revision/latest/scale-to-width-down/800?cb=20251130060026" },
            Card { id: "shiho_1293", name: "I Suggest Soy Sauce Ramen", character: "Shiho Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4e/I_Suggest_Soy_Sauce_Ramen.png/revision/latest/scale-to-width-down/800?cb=20251130060023" },
            Card { id: "shizuku_1294", name: "Happy Birthday!! 2025", character: "Shizuku Hinomori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/5/53/Happy_Birthday%21%21_2025_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20251201150926" },
            Card { id: "mafuyu_1295", name: "A Memory In My Hand", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e7/A_Memory_In_My_Hand_T.png/revision/latest/scale-to-width-down/800?cb=20251210030046" },
            Card { id: "kohane_1296", name: "A Thrilling Chase", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/dc/A_Thrilling_Chase_T.png/revision/latest/scale-to-width-down/800?cb=20251210030055" },
            Card { id: "luka_1297", name: "Amusement Foreseen", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6a/Amusement_Foreseen_T.png/revision/latest/scale-to-width-down/800?cb=20251210030046" },
            Card { id: "emu_1298", name: "Fun Sweet Friend!", character: "Emu Otori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d7/Fun_Sweet_Friend%21_T.png/revision/latest/scale-to-width-down/800?cb=20251210060016" },
            Card { id: "ichika_1299", name: "An Enticing VR Concert", character: "Ichika Hoshino", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0d/An_Enticing_VR_Concert.png/revision/latest/scale-to-width-down/800?cb=20251210060012" },
            Card { id: "haruka_1300", name: "An Unwavering Heart Lit With Passion", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/35/An_Unwavering_Heart_Lit_With_Passion_T.png/revision/latest/scale-to-width-down/800?cb=20251221031547" },
            Card { id: "airi_1301", name: "Turning Adversity Into Power!", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a6/Turning_Adversity_Into_Power%21_T.png/revision/latest/scale-to-width-down/800?cb=20251221031546" },
            Card { id: "len_1302", name: "The Stage Expert", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ea/The_Stage_Expert_T.png/revision/latest/scale-to-width-down/800?cb=20251221031545" },
            Card { id: "luka_1303", name: "Happy Anniversary!! 2026", character: "Megurine Luka", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f2/Happy_Anniversary%21%21_2026_%28Luka%29.png/revision/latest/scale-to-width-down/800?cb=20260125175651" },
            Card { id: "shizuku_1303", name: "The Moment Has Come", character: "Shizuku Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5f/The_Moment_Has_Come_T.png/revision/latest/scale-to-width-down/800?cb=20251221171547" },
            Card { id: "minori_1304", name: "Thinking About The Day We Meet Again", character: "Minori Hanasato", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/2/29/Thinking_About_The_Day_We_Meet_Again.png/revision/latest/scale-to-width-down/800?cb=20251221171633" },
            Card { id: "rin_1305", name: "Happy Anniversary!! 2025", character: "Kagamine Rin", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f1/Happy_Anniversary%21%21_2025_%28Rin%29.png/revision/latest/scale-to-width-down/800?cb=20251222152600" },
            Card { id: "len_1306", name: "Happy Anniversary!! 2025", character: "Kagamine Len", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/3/35/Happy_Anniversary%21%21_2025_%28Len%29.png/revision/latest/scale-to-width-down/800?cb=20251222153049" },
            Card { id: "shiho_1307", name: "This Seemingly Sunny Moment", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f1/This_Seemingly_Sunny_Moment_T.png/revision/latest/scale-to-width-down/800?cb=20251231030107" },
            Card { id: "emu_1308", name: "My Place To Come Back To", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a6/My_Place_To_Come_Back_To_T.png/revision/latest/scale-to-width-down/800?cb=20251231030115" },
            Card { id: "minori_dance_of_wishes", name: "Dance Of Wishes", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/81/Dance_Of_Wishes_T.png/revision/latest/scale-to-width-down/800?cb=20251231030116" },
            Card { id: "toya_1310", name: "A Read-Aloud's Tough Journey", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d9/A_Read-Aloud%27s_Tough_Journey_T.png/revision/latest/scale-to-width-down/800?cb=20251231030119" },
            Card { id: "rin_1311", name: "Cheering For Those Working Hard", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cc/Cheering_For_Those_Working_Hard_T.png/revision/latest/scale-to-width-down/800?cb=20251231030121" },
            Card { id: "tsukasa_1312", name: "Karma Showdown", character: "Tsukasa Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Karma_Showdown_T.png/revision/latest/scale-to-width-down/800?cb=20251231060023" },
            Card { id: "kohane_1313", name: "Memories Of The Oni", character: "Kohane Azusawa", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/17/Memories_Of_The_Oni.png/revision/latest/scale-to-width-down/800?cb=20251231060014" },
            Card { id: "shiho_1314", name: "Happy Birthday!! 2026", character: "Shiho Hinomori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ed/Happy_Birthday%21%21_2026_%28Shiho%29.png/revision/latest/scale-to-width-down/800?cb=20260103193139" },
            Card { id: "kanade_1315", name: "Throbbing Chest", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f4/Throbbing_Chest_T.png/revision/latest/scale-to-width-down/800?cb=20260111030034" },
            Card { id: "ena_1316", name: "The Windowsill At Dusk", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/68/The_Windowsill_At_Dusk_T.png/revision/latest/scale-to-width-down/800?cb=20260111030034" },
            Card { id: "meiko_1317", name: "What Needs Protection, What Has Shaken", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/59/What_Needs_Protection%2C_What_Has_Shaken_T.png/revision/latest/scale-to-width-down/800?cb=20260111030034" },
            Card { id: "mizuki_1318", name: "Sensing The Turbulence", character: "Mizuki Akiyama", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/4/47/Sensing_The_Turbulence_T.png/revision/latest/scale-to-width-down/800?cb=20260111060215" },
            Card { id: "toya_1320", name: "Burning Determination", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e7/Burning_Determination_T.png/revision/latest/scale-to-width-down/800?cb=20260121044026" },
            Card { id: "an_1321", name: "The Image In The Photo Frame", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2f/The_Image_In_The_Photo_Frame_T.png/revision/latest/scale-to-width-down/800?cb=20260121044039" },
            Card { id: "kaito_1322", name: "To Those Running At Full Speed", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0a/To_Those_Running_At_Full_Speed_T.png/revision/latest/scale-to-width-down/800?cb=20260121044037" },
            Card { id: "akito_1323", name: "If You Can't Give Up, Let's Do It Together", character: "Akito Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/4/47/If_You_Can%27t_Give_Up%2C_Let%27s_Do_It_Together_T.png/revision/latest/scale-to-width-down/800?cb=20260121060129" },
            Card { id: "kohane_1324", name: "Looking Forward To The Reunion", character: "Kohane Azusawa", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/94/Looking_Forward_To_The_Reunion.png/revision/latest/scale-to-width-down/800?cb=20260121060126" },
            Card { id: "mafuyu_1325", name: "Happy Birthday!! 2026", character: "Mafuyu Asahina", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9f/Happy_Birthday%21%21_2026_%28Mafuyu%29.png/revision/latest/scale-to-width-down/800?cb=20260122184707" },
            Card { id: "tsukasa_1327", name: "A Blow Of Love's Strike!", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/63/A_Blow_Of_Love%27s_Strike%21_T.png/revision/latest/scale-to-width-down/800?cb=20260131045347" },
            Card { id: "akito_1328", name: "Troublesome Adventure", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0b/Troublesome_Adventure_T.png/revision/latest/scale-to-width-down/800?cb=20260131032608" },
            Card { id: "mizuki_1329", name: "Fun Time Probing At One's Mind", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/69/Fun_Time_Probing_At_One%27s_Mind_T.png/revision/latest/scale-to-width-down/800?cb=20260131045437" },
            Card { id: "rui_1330", name: "A Sorcerer's True Skill", character: "Rui Kamishiro", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/79/A_Sorcerer%27s_True_Skill_T.png/revision/latest/scale-to-width-down/800?cb=20260131060131" },
            Card { id: "toya_1331", name: "The Sublime Scent of Tea Wafts Around", character: "Toya Aoyagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/7/74/The_Sublime_Scent_of_Tea_Wafts_Around.png/revision/latest/scale-to-width-down/800?cb=20260131060127" },
            Card { id: "kanade_1332", name: "Happy Birthday!! 2026", character: "Kanade Yoisaki", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cd/Happy_Birthday%21%21_2026_%28Kanade%29.png/revision/latest/scale-to-width-down/800?cb=20260205150022" },
            Card { id: "shiho_1333", name: "Making My \"Present\" Self Resound", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/96/Making_My_%22Present%22_Self_Resound_T.png/revision/latest/scale-to-width-down/800?cb=20260210030033" },
            Card { id: "saki_1334", name: "A Famous Producer Has Arrived!", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cf/A_Famous_Producer_Has_Arrived%21_T.png/revision/latest/scale-to-width-down/800?cb=20260210030031" },
            Card { id: "luka_1335", name: "The Best Practice Partner", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f2/The_Best_Practice_Partner_T.png/revision/latest/scale-to-width-down/800?cb=20260210030032" },
            Card { id: "ichika_1336", name: "Unexpected Mistakes Bring Smiles", character: "Ichika Hoshino", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ea/Unexpected_Mistakes_Bring_Smiles_T.png/revision/latest/scale-to-width-down/800?cb=20260210070055" },
            Card { id: "honami_1337", name: "Leader and Leader", character: "Honami Mochizuki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/1/12/Leader_and_Leader.png/revision/latest/scale-to-width-down/800?cb=20260210070336" },
            Card { id: "kaito_1338", name: "Happy Anniversary!! 2026", character: "KAITO", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/7/74/Happy_Anniversary%21%21_2026_%28KAITO%29.png/revision/latest/scale-to-width-down/800?cb=20260212150037" },
            Card { id: "emu_1339", name: "Surprise Lookalike?!", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/95/Surprise_Lookalike%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20260219041118" },
            Card { id: "rui_1340", name: "A Slapstick Shooting In Space!", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e7/A_Slapstick_Shooting_In_Space%21_T.png/revision/latest/scale-to-width-down/800?cb=20260219041628" },
            Card { id: "rin_1341", name: "Rin Wants To Tag Along!", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/af/Rin_Wants_To_Tag_Along%21_T.png/revision/latest/scale-to-width-down/800?cb=20260219041918" },
            Card { id: "nene_1342", name: "Battle In Front Of The Mirror", character: "Nene Kusanagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/2/28/Battle_In_Front_Of_The_Mirror_T.png/revision/latest/scale-to-width-down/800?cb=20260219095726" },
            Card { id: "tsukasa_1343", name: "On A Sleepless Night", character: "Tsukasa Tenma", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/97/On_A_Sleepless_Night.png/revision/latest/scale-to-width-down/800?cb=20260219100418" },
            Card { id: "kohane_1344", name: "Happy Birthday!! 2026", character: "Kohane Azusawa", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fb/Happy_Birthday%21%21_2026_%28Kohane%29.png/revision/latest/scale-to-width-down/800?cb=20260226004331" },
            Card { id: "ena_1345", name: "An Echoing Lullaby In The Nightmare World", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6f/An_Echoing_Lullaby_In_The_Nightmare_World_T.png/revision/latest/scale-to-width-down/800?cb=20260228030817" },
            Card { id: "kohane_1346", name: "Curiosity In The Dark Garden", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f2/Curiosity_In_The_Dark_Garden_T.png/revision/latest/scale-to-width-down/800?cb=20260228030818" },
            Card { id: "len_1347", name: "Pointing Out The Only Path Ahead", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0d/Pointing_Out_The_Only_Path_Ahead_T.png/revision/latest/scale-to-width-down/800?cb=20260228030817" },
            Card { id: "honami_1348", name: "The Feeling Of Being In This World", character: "Honami Mochizuki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/03/The_Feeling_Of_Being_In_This_World_T.png/revision/latest/scale-to-width-down/800?cb=20260228061001" },
            Card { id: "kanade_1349", name: "Invitation Of Gratitude", character: "Kanade Yoisaki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/96/Invitation_Of_Gratitude.png/revision/latest/scale-to-width-down/800?cb=20260228061427" },
            Card { id: "airi_1350", name: "Tears From My Heart", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d5/Tears_From_My_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20260310030132" },
            Card { id: "minori_1351", name: "Slip Of The Tongue", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b0/Slip_Of_The_Tongue_T.png/revision/latest/scale-to-width-down/800?cb=20260310030130" },
            Card { id: "shizuku_1352", name: "I Can't Decide!", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/58/I_Can%27t_Decide%21_T.png/revision/latest/scale-to-width-down/800?cb=20260310030131" },
            Card { id: "haruka_1353", name: "Focused Manga-Reading Time", character: "Haruka Kiritani", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/1/14/Focused_Manga-Reading_Time_T.png/revision/latest/scale-to-width-down/800?cb=20260310064229" },
            Card { id: "kaito_1354", name: "Gushing Fan Spirit", character: "KAITO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/39/Gushing_Fan_Spirit.png/revision/latest/scale-to-width-down/800?cb=20260310064714" },
            Card { id: "airi_1355", name: "Happy Birthday!! 2026", character: "Airi Momoi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bd/Happy_Birthday%21%21_2026_%28Airi%29.png/revision/latest/scale-to-width-down/800?cb=20260314150922" },
            Card { id: "mizuki_1356", name: "Struggles Of Making My Own Clothes", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ee/Struggles_Of_Making_My_Own_Clothes_T.png/revision/latest/scale-to-width-down/800?cb=20260320030026" },
            Card { id: "kanade_1357", name: "Morning Sun And Cocoa", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d8/Morning_Sun_And_Cocoa_T.png/revision/latest/scale-to-width-down/800?cb=20260320030028" },
            Card { id: "miku_1358", name: "Favorite Clothes", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cf/Favorite_Clothes_T.png/revision/latest/scale-to-width-down/800?cb=20260320030028" },
            Card { id: "emu_1358", name: "Smiley Stamp Rally", character: "Emu Otori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fd/Smiley_Stamp_Rally_T.png/revision/latest/scale-to-width-down/800?cb=20250930060014" },
            Card { id: "mafuyu_1359", name: "Understanding Because Of Miku", character: "Mafuyu Asahina", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/79/Understanding_Because_Of_Miku_T.png/revision/latest/scale-to-width-down/800?cb=20260320062136" },
            Card { id: "ena_1360", name: "A Rare Duo", character: "Ena Shinonome", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/33/A_Rare_Duo.png/revision/latest/scale-to-width-down/800?cb=20260320060730" },
            Card { id: "shizuku_1361", name: "Following Those Footprints", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fc/Following_Those_Footprints_T.png/revision/latest/scale-to-width-down/800?cb=20260330040321" },
            Card { id: "mafuyu_1362", name: "Because You Found Me", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/28/Because_You_Found_Me_T.png/revision/latest/scale-to-width-down/800?cb=20260330033540" },
            Card { id: "rui_1363", name: "What I Imagined", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/48/What_I_Imagined_T.png/revision/latest/scale-to-width-down/800?cb=20260330032737" },
            Card { id: "nene_1364", name: "The Feelings I Can't Convey", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1a/The_Feelings_I_Can%27t_Convey_T.png/revision/latest/scale-to-width-down/800?cb=20260330032539" },
            Card { id: "meiko_1365", name: "The Great Detective MEIKO?!", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/22/The_Great_Detective_MEIKO%3F%21_T.png/revision/latest/scale-to-width-down/800?cb=20260330032626" },
            Card { id: "tsukasa_1366", name: "A Youngster’s Passionate Words of Encouragement", character: "Tsukasa Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/A_Youngster%E2%80%99s_Passionate_Words_of_Encouragement_T.png/revision/latest/scale-to-width-down/800?cb=20260330093553" },
            Card { id: "emu_1367", name: "The Enthusiastic Cheerleading Captain", character: "Emu Otori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/f/fa/The_Enthusiastic_Cheerleading_Captain.png/revision/latest/scale-to-width-down/800?cb=20260330093619" },
            Card { id: "an_1368", name: "Caught A Glimpse Of Fangs", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/06/Caught_A_Glimpse_Of_Fangs_T.png/revision/latest/scale-to-width-down/800?cb=20260409030222" },
            Card { id: "akito_1369", name: "To Go Beyond This Wall", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d6/To_Go_Beyond_This_Wall_T.png/revision/latest/scale-to-width-down/800?cb=20260409030441" },
            Card { id: "luka_1370", name: "The Feeling Of Cheering You On Is The Best!", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d3/The_Feeling_Of_Cheering_You_On_Is_The_Best%21_T.png/revision/latest/scale-to-width-down/800?cb=20260409030317" },
            Card { id: "kohane_1371", name: "Polishing Song Lyrics", character: "Kohane Azusawa", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/61/Polishing_Song_Lyrics_T.png/revision/latest/scale-to-width-down/800?cb=20260409060248" },
            Card { id: "toya_1372", name: "The Will To Follow Through", character: "Toya Aoyagi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9d/The_Will_To_Follow_Through.png/revision/latest/scale-to-width-down/800?cb=20260409060259" },
            Card { id: "minori_1373", name: "Happy Birthday!! 2026", character: "Minori Hanasato", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c0/Happy_Birthday%21%21_2026_%28Minori%29.png/revision/latest/scale-to-width-down/800?cb=20260409150209" },
            Card { id: "miku_1374", name: "The Joy Of Being Able To Help", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/74/The_Joy_Of_Being_Able_To_Help_T.png/revision/latest/scale-to-width-down/800?cb=20260418031718" },
            Card { id: "ichika_1375", name: "Four Mikus", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7d/Four_Mikus_T.png/revision/latest/scale-to-width-down/800?cb=20260418031003" },
            Card { id: "haruka_1376", name: "To The Light In The Dark", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f1/To_The_Light_In_The_Dark_T.png/revision/latest/scale-to-width-down/800?cb=20260418031134" },
            Card { id: "emu_1377", name: "Face Forward And Keep Walking", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/29/Face_Forward_And_Keep_Walking_T.png/revision/latest/scale-to-width-down/800?cb=20260418031341" },
            Card { id: "kanade_1378", name: "Do You Have Enough Energy?", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2d/Do_You_Have_Enough_Energy%3F_T.png/revision/latest/scale-to-width-down/800?cb=20260418031553" },
            Card { id: "ena_1379", name: "Happy Birthday!! 2026", character: "Ena Shinonome", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ef/Happy_Birthday%21%21_2026_%28Ena%29.png/revision/latest/scale-to-width-down/800?cb=20260425154925" },
            Card { id: "honami_1380", name: "Because Everyone Was Here", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/82/Because_Everyone_Was_Here_T.png/revision/latest/scale-to-width-down/800?cb=20260430093142" },
            Card { id: "saki_1381", name: "An Unexpected Encounter!", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b2/An_Unexpected_Encounter%21_T.png/revision/latest/scale-to-width-down/800?cb=20260430093315" },
            Card { id: "len_1382", name: "A Surprising Early Visitor", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/37/A_Surprising_Early_Visitor_T.png/revision/latest/scale-to-width-down/800?cb=20260430093416" },
            Card { id: "shiho_1383", name: "Picture Books Together", character: "Shiho Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/2/25/Picture_Books_Together_T.png/revision/latest/scale-to-width-down/800?cb=20260430093533" },
            Card { id: "ichika_1384", name: "The Yakisoba Bun Museum I Long For", character: "Ichika Hoshino", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2d/The_Yakisoba_Bun_Museum_I_Long_For.png/revision/latest/scale-to-width-down/800?cb=20260430093608" },
            Card { id: "saki_1385", name: "Happy Birthday!! 2026", character: "Saki Tenma", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6c/Happy_Birthday%21%21_2026_%28Saki%29.png/revision/latest/scale-to-width-down/800?cb=20260504154652" },
            Card { id: "kohane_1386", name: "An Unknown Gaze", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/85/An_Unknown_Gaze_T.png/revision/latest/scale-to-width-down/800?cb=20260508034735" },
            Card { id: "akito_1387", name: "Did You Even Hear Me?", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/51/Did_You_Even_Hear_Me%3F_T.png/revision/latest/scale-to-width-down/800?cb=20260508034911" },
            Card { id: "toya_1388", name: "Having A Polite Glass", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Having_A_Polite_Glass_T.png/revision/latest/scale-to-width-down/800?cb=20260508035043" },
            Card { id: "an_1389", name: "How Many Meters Is It!?", character: "An Shiraishi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/4/47/How_Many_Meters_Is_It%21%3F_T.png/revision/latest/scale-to-width-down/800?cb=20260508061617" },
            Card { id: "kaito_1390", name: "Welcome To The Party!", character: "KAITO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/36/Welcome_To_The_Party%21.png/revision/latest/scale-to-width-down/800?cb=20260508061515" },
            Card { id: "tsukasa_1391", name: "Happy Birthday!! 2026", character: "Tsukasa Tenma", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/1/11/Happy_Birthday%21%21_2026_%28Tsukasa%29.png/revision/latest/scale-to-width-down/800?cb=20260512153533" },
            Card { id: "rin_1392", name: "Imitating Dancing♪", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4a/Imitating_Dancing%E2%99%AA_T.png/revision/latest/scale-to-width-down/800?cb=20260517031228" },
            Card { id: "len_1393", name: "Overlapping Glimmers", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e6/Overlapping_Glimmers_T.png/revision/latest/scale-to-width-down/800?cb=20260517031347" },
            Card { id: "shiho_1394", name: "Putting In Feelings And Passion", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2b/Putting_In_Feelings_And_Passion_T.png/revision/latest/scale-to-width-down/800?cb=20260517030531" },
            Card { id: "minori_fervor_coaching", name: "Fervor Coaching!?", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/Fervor_Coaching%21%3F_T.png/revision/latest/scale-to-width-down/800?cb=20260517030712" },
            Card { id: "an_1396", name: "Our First Setback", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/77/Our_First_Setback_T.png/revision/latest/scale-to-width-down/800?cb=20260517030850" },
            Card { id: "tsukasa_1397", name: "A Straightforward Speech", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d9/A_Straightforward_Speech_T.png/revision/latest/scale-to-width-down/800?cb=20260517031102" },
            Card { id: "toya_1398", name: "Happy Birthday!! 2026", character: "Toya Aoyagi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d6/Happy_Birthday%21%21_2026_%28Toya%29.png/revision/latest/scale-to-width-down/800?cb=20260520154639" },
            Card { id: "mizuki_1399", name: "A Little Time With A Little You", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5e/A_Little_Time_With_A_Little_You_T.png/revision/latest/scale-to-width-down/800?cb=20260531030131" },
            Card { id: "airi_1400", name: "Like A Princess!?", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/08/Like_A_Princess%21%3F_T.png/revision/latest/scale-to-width-down/800?cb=20260531030128" },
            Card { id: "kaito_1401", name: "SEKAI's Idea Man", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/ce/SEKAI%27s_Idea_Man_T.png/revision/latest/scale-to-width-down/800?cb=20260531030130" },
            Card { id: "shizuku_1402", name: "In Search of the Perfect Material", character: "Shizuku Hinomori", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/b/ba/In_Search_of_the_Perfect_Material_T.png/revision/latest/scale-to-width-down/800?cb=20260531061817" },
            Card { id: "kanade_1403", name: "Once It Takes Shape", character: "Kanade Yoisaki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e5/Once_It_Takes_Shape.png/revision/latest/scale-to-width-down/800?cb=20260531061617" },
            Card { id: "luka_1404", name: "An Entrusted Wish", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/46/An_Entrusted_Wish_T.png/revision/latest/scale-to-width-down/800?cb=20260608032146" },
            Card { id: "honami_1405", name: "The Me Right Now", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/93/The_Me_Right_Now_T.png/revision/latest/scale-to-width-down/800?cb=20260608032302" },
            Card { id: "shizuku_1406", name: "My Feelings Shown In One Cut", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/86/My_Feelings_Shown_In_One_Cut_T.png/revision/latest/scale-to-width-down/800?cb=20260608032424" },
            Card { id: "kohane_1407", name: "A Song That Reaches Your Inner Heart", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/31/A_Song_That_Reaches_Your_Inner_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20260608032558" },
            Card { id: "mafuyu_1408", name: "A Smile Revealed In The Rain", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5a/A_Smile_Revealed_In_The_Rain_T.png/revision/latest/scale-to-width-down/800?cb=20260608032925" },
            Card { id: "rui_1409", name: "Happy Birthday!! 2026", character: "Rui Kamishiro", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d9/Happy_Birthday%21%21_2026_%28Rui%29.png/revision/latest/scale-to-width-down/800?cb=20260619150646" },
            Card { id: "tsukasa_1410", name: "Chaos Burning The Body", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b4/Chaos_Burning_The_Body_T.png/revision/latest/scale-to-width-down/800?cb=20260620025259" },
            Card { id: "emu_1411", name: "Always Deep In My Heart", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/de/Always_Deep_In_My_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20260620025426" },
            Card { id: "rui_1412", name: "The End Of Sorrow", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e8/The_End_Of_Sorrow_T.png/revision/latest/scale-to-width-down/800?cb=20260620025059" },
            Card { id: "len_1414", name: "Little Hero", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/37/Little_Hero.png/revision/latest/scale-to-width-down/800?cb=20260620075510" },
            Card { id: "toya_1415", name: "Coming Back Home Together", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5d/Coming_Back_Home_Together_T.png/revision/latest/scale-to-width-down/800?cb=20260630031542" },
            Card { id: "nene_1416", name: "A \"Me\" That Seems Like You", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/dc/A_%22Me%22_That_Seems_Like_You_T.png/revision/latest/scale-to-width-down/800?cb=20260630031658" },
            Card { id: "minori_1417", name: "Adorable Support", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/35/Adorable_Support_T.png/revision/latest/scale-to-width-down/800?cb=20260630031036" },
            Card { id: "haruka_1418", name: "A Million-Pointer Smile", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/17/A_Million-Pointer_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20260630031239" },
            Card { id: "miku_1419", name: "A Close Interview With Miku!", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4c/A_Close_Interview_With_Miku%21_T.png/revision/latest/scale-to-width-down/800?cb=20260630031418" },
            Card { id: "airi_1420", name: "All-Out Gymnastics Sister!", character: "Airi Momoi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/cb/All-Out_Gymnastics_Sister%21_T.png/revision/latest/scale-to-width-down/800?cb=20260630061805" },
            Card { id: "shizuku_1421", name: "Helping With A Wonderful Smile", character: "Shizuku Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Helping_With_A_Wonderful_Smile.png/revision/latest/scale-to-width-down/800?cb=20260630061336" },
            Card { id: "ena_1422", name: "Flowers Blooming In Indigo", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/5c/Flowers_Blooming_In_Indigo_T.png/revision/latest/scale-to-width-down/800?cb=20260709030022" },
            Card { id: "mafuyu_1423", name: "Tracing Memories With My Fingertips", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/52/Tracing_Memories_With_My_Fingertips_T.png/revision/latest/scale-to-width-down/800?cb=20260709030048" },
            Card { id: "meiko_1424", name: "A Calm Evening", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a9/A_Calm_Evening_T.png/revision/latest/scale-to-width-down/800?cb=20260709030058" },
            Card { id: "kanade_1425", name: "Speed Beyond Expectation!?", character: "Kanade Yoisaki", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/2/25/Speed_Beyond_Expectation%21%3F_T.png/revision/latest/scale-to-width-down/800?cb=20260709060051" },
            Card { id: "mizuki_1426", name: "No Matter Where, If We're Together", character: "Mizuki Akiyama", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a4/No_Matter_Where%2C_If_We%27re_Together.png/revision/latest/scale-to-width-down/800?cb=20260709060112" },
            Card { id: "nene_1427", name: "Happy Birthday!! 2026", character: "Nene Kusanagi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Happy_Birthday%21%21_2026_%28Nene%29.png/revision/latest/scale-to-width-down/800?cb=20260715150012" },
            Card { id: "kaito_1428", name: "Seeing You Off To The Sky", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4b/Seeing_You_Off_To_The_Sky_T.png/revision/latest/scale-to-width-down/800?cb=20260719031341" },
            Card { id: "saki_1429", name: "The Resignation Of That Day", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/81/The_Resignation_Of_That_Day_T.png/revision/latest/scale-to-width-down/800?cb=20260719031401" },
            Card { id: "toya_1430", name: "Received Wishes", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/73/Received_Wishes_T.png/revision/latest/scale-to-width-down/800?cb=20260719031312" },
            Card { id: "rui_1431", name: "A Clouded Heart", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f3/A_Clouded_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20260719031235" },
            Card { id: "nene_1431", name: "Facing The Suffering", character: "Nene Kusanagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0e/Facing_The_Suffering_T.png/revision/latest/scale-to-width-down/800?cb=20260620070825" },
            Card { id: "mizuki_1432", name: "Overlapping Thoughts From The Past", character: "Mizuki Akiyama", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/a/a2/Overlapping_Thoughts_From_The_Past_T.png/revision/latest/scale-to-width-down/800?cb=20260719031250" },
            Card { id: "an_1433", name: "Happy Birthday!! 2026", character: "An Shiraishi", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ec/Happy_Birthday%21%21_2026_%28An%29.png/revision/latest/scale-to-width-down/800?cb=20260721150316" },
            Card { id: "ichika_1434", name: "A Choice Made Without Regret", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/1e/A_Choice_Made_Without_Regret_T.png/revision/latest/scale-to-width-down/800?cb=20260731052412" },
            Card { id: "shiho_1435", name: "Something Lurking Deep Within My Heart", character: "Shiho Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f7/Something_Lurking_Deep_Within_My_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20260731052518" },
            Card { id: "rin_1436", name: "Too Much To Do!?", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/be/Too_Much_To_Do%21%3F_T.png/revision/latest/scale-to-width-down/800?cb=20260731052622" },
            Card { id: "len_1437", name: "Watching Over That Choice", character: "Kagamine Len", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/6/62/Watching_Over_That_Choice_T.png/revision/latest/scale-to-width-down/800?cb=20260731215520" },
            Card { id: "honami_1438", name: "A Delicious Cheer", character: "Honami Mochizuki", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c3/A_Delicious_Cheer.png/revision/latest/scale-to-width-down/800?cb=20260731215556" },
            Card { id: "ichika_1439", name: "Happy Birthday!! 2026", character: "Ichika Hoshino", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0c/Happy_Birthday%21%21_2026_%28Ichika%29.png/revision/latest/scale-to-width-down/800?cb=20260818211650" },
            Card { id: "haruka_1440", name: "With Passion Toward The Semifinals", character: "Haruka Kiritani", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/66/With_Passion_Toward_The_Semifinals_T.png/revision/latest/scale-to-width-down/800?cb=20260809030517" },
            Card { id: "minori_1441", name: "A Brief Parting", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/01/A_Brief_Parting_T.png/revision/latest/scale-to-width-down/800?cb=20260809030431" },
            Card { id: "shizuku_1442", name: "To Respond To Your Trust", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/66/To_Respond_To_Your_Trust_T.png/revision/latest/scale-to-width-down/800?cb=20260809030455" },
            Card { id: "kaito_1443", name: "Advice From Personal Experience", character: "KAITO", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/9/98/Advice_From_Personal_Experience_T.png/revision/latest/scale-to-width-down/800?cb=20260809060308" },
            Card { id: "airi_1444", name: "With One Approach", character: "Airi Momoi", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/84/With_One_Approach.png/revision/latest/scale-to-width-down/800?cb=20260809060124" },
            Card { id: "meiko_1445", name: "Between The Waves", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d7/Between_The_Waves_T.png/revision/latest/scale-to-width-down/800?cb=20260817032503" },
            Card { id: "shizuku_1445", name: "Determined Brilliance", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6f/Determined_Brilliance_T.png/revision/latest/scale-to-width-down/800?cb=20241211030029" },
            Card { id: "minori_1446", name: "Moved Beyond Words", character: "Minori Hanasato", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c3/Moved_Beyond_Words_T.png/revision/latest/scale-to-width-down/800?cb=20241211030029" },
            Card { id: "airi_1446", name: "Something That Can Strengthen Your Dreams", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e1/Something_That_Can_Strengthen_Your_Dreams_T.png/revision/latest/scale-to-width-down/800?cb=20260817032431" },
            Card { id: "miku_1447", name: "That Glint In Your Eye", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/02/That_Glint_In_Your_Eye_T.png/revision/latest/scale-to-width-down/800?cb=20241211030029" },
            Card { id: "akito_1447", name: "Words That Hit My Back", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f7/Words_That_Hit_My_Back_T.png/revision/latest/scale-to-width-down/800?cb=20260817032404" },
            Card { id: "nene_1448", name: "Guide Of The Forest", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/09/Guide_Of_The_Forest_T.png/revision/latest/scale-to-width-down/800?cb=20260817032333" },
            Card { id: "ena_1449", name: "The Things I Couldn't Say Back Then", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9f/The_Things_I_Couldn%27t_Say_Back_Then_T.png/revision/latest/scale-to-width-down/800?cb=20260817032533" },
            Card { id: "mizuki_1450", name: "Happy Birthday!! 2026", character: "Mizuki Akiyama", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/3/33/Happy_Birthday%21%21_2026_%28Mizuki%29.png/revision/latest/scale-to-width-down/800?cb=20260822150227" },
            Card { id: "miku_1451", name: "Happy Anniversary!! 2026", character: "Hatsune Miku", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/5/59/Happy_Anniversary%21%21_2026_%28Miku%29.png/revision/latest/scale-to-width-down/800?cb=20260826150621" },
            Card { id: "luka_1452", name: "Yay, We're Getting Along!", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3f/Yay%2C_We%27re_Getting_Along%21_T.png/revision/latest/scale-to-width-down/800?cb=20260829063730" },
            Card { id: "len_1453", name: "A Fruitful Chat About Len", character: "Kagamine Len", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/69/A_Fruitful_Chat_About_Len_T.png/revision/latest/scale-to-width-down/800?cb=20260829063544" },
            Card { id: "kaito_1454", name: "Putting My Eager Feelings On A Spoon", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/db/Putting_My_Eager_Feelings_On_A_Spoon_T.png/revision/latest/scale-to-width-down/800?cb=20260829063837" },
            Card { id: "miku_1455", name: "First Class Meeting In A While", character: "Hatsune Miku", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/86/First_Class_Meeting_In_A_While.png/revision/latest/scale-to-width-down/800?cb=20260829065354" },
            Card { id: "rin_1456", name: "Decorating The Place With Balloons♪", character: "Kagamine Rin", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3b/Decorating_The_Place_With_Balloons%E2%99%AA.png/revision/latest/scale-to-width-down/800?cb=20260829065514" },
            Card { id: "meiko_1457", name: "Should We Politely Split Into Teams?", character: "MEIKO", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/68/Should_We_Politely_Split_Into_Teams%3F.png/revision/latest/scale-to-width-down/800?cb=20260829070017" },
            Card { id: "ichika_1458", name: "Mozaik Role (Reloaded) (Card)", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/88/Mozaik_Role_%28Reloaded%29_%28Card%29.png/revision/latest/scale-to-width-down/800?cb=20260903060505" },
            Card { id: "shizuku_1459", name: "Romeo to Cinderella (Card)", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/b1/Romeo_to_Cinderella_%28Card%29.png/revision/latest/scale-to-width-down/800?cb=20260903060602" },
            Card { id: "an_1460", name: "PaⅢ.SENSATION (Card)", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/df/Pa%E2%85%A2.SENSATION_%28Card%29.png/revision/latest/scale-to-width-down/800?cb=20260903060618" },
            Card { id: "tsukasa_1461", name: "Buriki no Dance", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/6/60/Buriki_no_Dance_%28Card%29.png/revision/latest/scale-to-width-down/800?cb=20260903060659" },
            Card { id: "kanade_1462", name: "Shadow Shadow", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/57/Shadow_Shadow_%28Card%29.png/revision/latest/scale-to-width-down/800?cb=20260903061753" },
            Card { id: "meiko_1463", name: "Yoidore Shirazu", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/9c/Yoidore_Shirazu_%28Card%29.png/revision/latest/scale-to-width-down/800?cb=20260903060733" },
            Card { id: "emu_1464", name: "Happy Birthday!! 2026", character: "Emu Otori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/3/3d/Happy_Birthday%21%21_2026_%28Emu%29.png/revision/latest/scale-to-width-down/800?cb=20260904150300" },
            Card { id: "akito_1465", name: "Scattered Ripples", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/9/95/Scattered_Ripples_T.png/revision/latest/scale-to-width-down/800?cb=20260906031147" },
            Card { id: "toya_1466", name: "Sharing Joy For The First Time", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bf/Sharing_Joy_For_The_First_Time_T.png/revision/latest/scale-to-width-down/800?cb=20260906031308" },
            Card { id: "rin_1467", name: "Feelings And Singing Voices Overlapping", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2a/Feelings_And_Singing_Voices_Overlapping_T.png/revision/latest/scale-to-width-down/800?cb=20260906031412" },
            Card { id: "an_1468", name: "Communicating Through Origami!", character: "An Shiraishi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bf/Communicating_Through_Origami%21_T.png/revision/latest/scale-to-width-down/800?cb=20260906060211" },
            Card { id: "kohane_1469", name: "My Favorite Photo", character: "Kohane Azusawa", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/59/My_Favorite_Photo.png/revision/latest/scale-to-width-down/800?cb=20260906060630" },
            Card { id: "nene_1470", name: "Burning That Longing Into My Memory", character: "Nene Kusanagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d4/Burning_That_Longing_Into_My_Memory_T.png/revision/latest/scale-to-width-down/800?cb=20260914034151" },
            Card { id: "emu_1471", name: "Full Power English!", character: "Emu Otori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/Full_Power_English%21_T.png/revision/latest/scale-to-width-down/800?cb=20260914034018" },
            Card { id: "luka_1472", name: "A Quiet Prayer", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2a/A_Quiet_Prayer_T.png/revision/latest/scale-to-width-down/800?cb=20260914033814" },
            Card { id: "rui_1473", name: "Get a Good One", character: "Rui Kamishiro", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/8/86/Get_a_Good_One_T.png/revision/latest/scale-to-width-down/800?cb=20260914073016" },
            Card { id: "len_1474", name: "American Size is Full of Dream?", character: "Kagamine Len", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/4/40/American_Size_is_Full_of_Dream%3F.png/revision/latest/scale-to-width-down/800?cb=20260914072910" },
            Card { id: "saki_1475", name: "Feelings Kept Inside", character: "Saki Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e5/Feelings_Kept_Inside_T.png/revision/latest/scale-to-width-down/800?cb=20260930030952" },
            Card { id: "miku_1476", name: "A Future We Can Walk Toward Together", character: "Hatsune Miku", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/83/A_Future_We_Can_Walk_Toward_Together_T.png/revision/latest/scale-to-width-down/800?cb=20260930031251" },
            Card { id: "airi_1477", name: "Memories We Write Together", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/d/d0/Memories_We_Write_Together_T.png/revision/latest/scale-to-width-down/800?cb=20260930031900" },
            Card { id: "kohane_1478", name: "Jumping Towards Great Feats", character: "Kohane Azusawa", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bb/Jumping_Towards_Great_Feats_T.png/revision/latest/scale-to-width-down/800?cb=20260930031745" },
            Card { id: "rui_1479", name: "A Device That Brings Smiles", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/0b/A_Device_That_Brings_Smiles_T.png/revision/latest/scale-to-width-down/800?cb=20260930031623" },
            Card { id: "ena_1480", name: "A Message For The Future", character: "Ena Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8e/A_Message_For_The_Future_T.png/revision/latest/scale-to-width-down/800?cb=20260930031409" },
            Card { id: "ichika_1481", name: "Quiet And Concentrated!", character: "Ichika Hoshino", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/c/c5/Quiet_And_Concentrated%21_T.png/revision/latest/scale-to-width-down/800?cb=20260930130417" },
            Card { id: "haruka_1482", name: "Happy Birthday!! 2026", character: "Haruka Kiritani", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/6/6c/Happy_Birthday%21%21_2026_%28Haruka%29.png/revision/latest/scale-to-width-down/800?cb=20261001082928" },
            Card { id: "honami_1483", name: "Feelings Left Behind", character: "Honami Mochizuki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/4/46/Feelings_Left_Behind_T.png/revision/latest/scale-to-width-down/800?cb=20261012030022" },
            Card { id: "ichika_1484", name: "For Now, Stay By My Side", character: "Ichika Hoshino", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e2/For_Now%2C_Stay_By_My_Side_T.png/revision/latest/scale-to-width-down/800?cb=20261012030022" },
            Card { id: "meiko_1485", name: "Advice From Your Senior", character: "MEIKO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/82/Advice_From_Your_Senior_T.png/revision/latest/scale-to-width-down/800?cb=20261012030022" },
            Card { id: "saki_1486", name: "Next Time for Sure, With Everyone", character: "Saki Tenma", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/4/4f/Next_Time_for_Sure%2C_With_Everyone_T.png/revision/latest/scale-to-width-down/800?cb=20261012071118" },
            Card { id: "shiho_1487", name: "This Dream I'm Aiming For", character: "Shiho Hinomori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/2/2f/This_Dream_I%27m_Aiming_For.png/revision/latest/scale-to-width-down/800?cb=20261012071126" },
            Card { id: "honami_1488", name: "Happy Birthday!! 2026", character: "Honami Mochizuki", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f8/Happy_Birthday%21%21_2026_%28Honami%29.png/revision/latest/scale-to-width-down/800?cb=20261022154424" },
            Card { id: "kanade_1489", name: "At The End Of Darkness", character: "Kanade Yoisaki", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/b/bb/At_The_End_Of_Darkness_T.png/revision/latest/scale-to-width-down/800?cb=20261031030025" },
            Card { id: "mafuyu_1490", name: "A Little Bit Of Warmth", character: "Mafuyu Asahina", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/75/A_Little_Bit_Of_Warmth_T.png/revision/latest/scale-to-width-down/800?cb=20261031030026" },
            Card { id: "luka_1491", name: "To Break The Lock", character: "Megurine Luka", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/f5/To_Break_The_Lock_T.png/revision/latest/scale-to-width-down/800?cb=20261031030026" },
            Card { id: "ena_1492", name: "Keeping One's Resolve in Heart", character: "Ena Shinonome", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/7/7b/Keeping_One%27s_Resolve_in_Heart_T.png/revision/latest/scale-to-width-down/800?cb=20261031104729" },
            Card { id: "mizuki_1493", name: "Balancing Studies And Fun", character: "Mizuki Akiyama", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/5/55/Balancing_Studies_And_Fun.png/revision/latest/scale-to-width-down/800?cb=20261031104759" },
            Card { id: "meiko_1494", name: "Happy Anniversary!! 2026", character: "MEIKO", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/1/17/Happy_Anniversary%21%21_2026_%28MEIKO%29.png/revision/latest/scale-to-width-down/800?cb=20261031150118" },
            Card { id: "akito_1495", name: "Happy Birthday!! 2026", character: "Akito Shinonome", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/5/51/Happy_Birthday%21%21_2026_%28Akito%29.png/revision/latest/scale-to-width-down/800?cb=20261107162117" },
            Card { id: "shizuku_1496", name: "Hugging With The Tears That Spill", character: "Shizuku Hinomori", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8f/Hugging_With_The_Tears_That_Spill_T.png/revision/latest/scale-to-width-down/800?cb=20261111041505" },
            Card { id: "airi_1497", name: "Matters That Were Overlooked", character: "Airi Momoi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/7/70/Matters_That_Were_Overlooked_T.png/revision/latest/scale-to-width-down/800?cb=20261111041633" },
            Card { id: "rin_1498", name: "Beyond That Glittering Smile", character: "Kagamine Rin", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/eb/Beyond_That_Glittering_Smile_T.png/revision/latest/scale-to-width-down/800?cb=20261111041616" },
            Card { id: "minori_1499", name: "Because I Decided To Do It!", character: "Minori Hanasato", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/e/ea/Because_I_Decided_To_Do_It%21_T.png/revision/latest/scale-to-width-down/800?cb=20261111060127" },
            Card { id: "haruka_1500", name: "Believing In My Friends", character: "Haruka Kiritani", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/8/8d/Believing_In_My_Friends.png/revision/latest/scale-to-width-down/800?cb=20261111060122" },
            Card { id: "toya_1501", name: "Holding the Silhouette of \"Heat\" In One's Hands", character: "Toya Aoyagi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/e/e9/Holding_the_Silhouette_of_%22Heat%22_In_One%27s_Hands_T.png/revision/latest/scale-to-width-down/800?cb=20261130030200" },
            Card { id: "an_1502", name: "Can't Focus On Lessons", character: "An Shiraishi", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/f/ff/Can%27t_Focus_On_Lessons_T.png/revision/latest/scale-to-width-down/800?cb=20261130030245" },
            Card { id: "akito_1503", name: "Provocation Should Be Met With Provocation", character: "Akito Shinonome", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/3/32/Provocation_Should_Be_Met_With_Provocation_T.png/revision/latest/scale-to-width-down/800?cb=20261130030322" },
            Card { id: "rin_1504", name: "A Sigh Of Relief", character: "Kagamine Rin", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/9/99/A_Sigh_Of_Relief_T.png/revision/latest/scale-to-width-down/800?cb=20261130061625" },
            Card { id: "kohane_1505", name: "A Reliable Ally", character: "Kohane Azusawa", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/9/91/A_Reliable_Ally.png/revision/latest/scale-to-width-down/800?cb=20261130061639" },
            Card { id: "shizuku_1506", name: "Happy Birthday!! 2026", character: "Shizuku Hinomori", rarity: 5, image: "https://static.wikia.nocookie.net/projectsekai/images/3/38/Happy_Birthday%21%21_2026_%28Shizuku%29.png/revision/latest/scale-to-width-down/800?cb=20261202155619" },
            Card { id: "rui_1507", name: "An Irresistible Pull", character: "Rui Kamishiro", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/15/An_Irresistible_Pull_T.png/revision/latest/scale-to-width-down/800?cb=20261211031344" },
            Card { id: "tsukasa_1508", name: "Lively Voice Training!", character: "Tsukasa Tenma", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/0/03/Lively_Voice_Training%21_T.png/revision/latest/scale-to-width-down/800?cb=20261211031314" },
            Card { id: "kaito_1509", name: "The Resolve to Stay Close Together", character: "KAITO", rarity: 4, image: "https://static.wikia.nocookie.net/projectsekai/images/1/13/The_Resolve_to_Stay_Close_Together_T.png/revision/latest/scale-to-width-down/800?cb=20261211031234" },
            Card { id: "nene_1510", name: "A Small Sense Of Discomfort", character: "Nene Kusanagi", rarity: 3, image: "https://static.wikia.nocookie.net/projectsekai/images/f/ff/A_Small_Sense_Of_Discomfort_T.png/revision/latest/scale-to-width-down/800?cb=20261211060218" },
            Card { id: "emu_1511", name: "Looking For Miracle Crystals", character: "Emu Otori", rarity: 2, image: "https://static.wikia.nocookie.net/projectsekai/images/6/62/Looking_For_Miracle_Crystals.png/revision/latest/scale-to-width-down/800?cb=20261211060204" },
        ];

        pub fn find_card(id: &str) -> Option<&'static Card> {
            CARDS.iter().find(|c| c.id == id)
        }

        /// Quay thẻ theo đúng tỉ lệ Project SEKAI:
        /// - Thường: Birthday/Anniv (5★) 0.5%, 4★ 3.0%, 3★ 8.5%, 2★ 87.0%, 1★ 1.0%
        /// - Lần thứ 10 (guaranteed_3star_plus): Birthday/Anniv 0.5%, 4★ 3.0%, 3★ 96.5%
        pub fn roll_card(guaranteed_3star_plus: bool) -> &'static Card {
            let mut rng = rand::thread_rng();
            let roll: f64 = rng.gen();

            let target_rarity = if guaranteed_3star_plus {
                if roll < 0.005 {
                    5
                } else if roll < 0.035 {
                    4
                } else {
                    3
                }
            } else if roll < 0.005 {
                5
            } else if roll < 0.035 {
                4
            } else if roll < 0.120 {
                3
            } else if roll < 0.990 {
                2
            } else {
                1
            };

            let pool: Vec<&'static Card> = CARDS
                .iter()
                .filter(|c| c.rarity == target_rarity)
                .collect();

            pool.choose(&mut rng)
                .copied()
                .unwrap_or_else(|| CARDS.choose(&mut rng).expect("CARDS is non-empty"))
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
            AutocompleteChoice, ButtonStyle, ComponentInteractionCollector, CreateActionRow,
            CreateButton, CreateEmbed, CreateEmbedFooter, CreateInteractionResponse,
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
            ButtonStyle, ComponentInteractionCollector, ComponentInteractionDataKind,
            CreateActionRow, CreateAttachment, CreateButton, CreateEmbed, CreateEmbedFooter,
            CreateInteractionResponse, CreateInteractionResponseMessage, CreateSelectMenu,
            CreateSelectMenuKind, CreateSelectMenuOption,
        };
        use rand::Rng;

        use crate::data::cards::{find_card, rarity_label, roll_card, Card};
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
            ctx.defer().await?;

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
            // Defer ngay để tránh lỗi 10062 (Unknown interaction) khi DB phản hồi chậm quá 3 giây.
            ctx.defer().await?;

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

            ctx.defer().await?;

            let mut user = ctx.data().db.get_user(user_id).await?;
            if user.gems < cost {
                ctx.say(format!("❌ Bạn cần {cost} 💎 để quay gacha x{rolls}."))
                    .await?;
                return Ok(());
            }

            user.gems -= cost;
            let mut inventory = ctx.data().db.get_inventory(user_id).await?;

            let rolled_cards: Vec<_> = (0..rolls)
                .map(|i| roll_card(rolls == 10 && i == 9))
                .collect();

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
                    "**{}**\n   {} • {}\n\n",
                    card.name,
                    rarity_label(card.rarity),
                    card.character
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
                "Tỉ lệ: 🎂 0.5% • 4★ 3% • 3★ 8.5% • 2★ 87% • 1★ 1% (x10 đảm bảo ≥ 3★)",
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

            let results: Vec<&'static str> = (0..10).map(|i| roll_card(i == 9).id).collect();
            let png_bytes = create_gacha_grid(&results, &ctx.data().http).await?;
            let attachment = CreateAttachment::bytes(png_bytes, "test_gacha.png");

            ctx.send(poise::CreateReply::default().attachment(attachment))
                .await?;
            Ok(())
        }

        fn build_inventory_components(
            cards: &[&'static Card],
            page: usize,
            total_pages: usize,
        ) -> Vec<CreateActionRow> {
            let start = page * 25;
            let end = (start + 25).min(cards.len());
            let options: Vec<CreateSelectMenuOption> = cards[start..end]
                .iter()
                .map(|card| {
                    let label: String = card.name.chars().take(100).collect();
                    let desc: String = format!("{} | {}", rarity_label(card.rarity), card.character)
                        .chars()
                        .take(100)
                        .collect();
                    CreateSelectMenuOption::new(label, card.id).description(desc)
                })
                .collect();

            let select_menu = CreateSelectMenu::new(
                "inventory_select",
                CreateSelectMenuKind::String { options },
            )
            .placeholder(format!("Chọn card để xem ảnh (Trang {}/{total_pages})...", page + 1));

            let mut rows = vec![CreateActionRow::SelectMenu(select_menu)];
            if total_pages > 1 {
                rows.push(CreateActionRow::Buttons(vec![
                    CreateButton::new("inv_prev")
                        .emoji('⬅')
                        .style(ButtonStyle::Secondary),
                    CreateButton::new("inv_next")
                        .emoji('➡')
                        .style(ButtonStyle::Secondary),
                ]));
            }
            rows
        }

        /// Xem bộ sưu tập thẻ của bạn
        #[poise::command(slash_command)]
        pub async fn inventory(ctx: Context<'_>) -> Result<(), Error> {
            ctx.defer().await?;

            let owned_ids = ctx.data().db.get_inventory(ctx.author().id.get()).await?;

            if owned_ids.is_empty() {
                ctx.say("📦 Bạn chưa sở hữu card nào.").await?;
                return Ok(());
            }

            let mut seen = HashSet::new();
            let mut owned_cards: Vec<&'static Card> = Vec::new();
            for card_id in &owned_ids {
                if !seen.insert(card_id.as_str()) {
                    continue;
                }
                if let Some(card) = find_card(card_id) {
                    owned_cards.push(card);
                }
            }

            if owned_cards.is_empty() {
                ctx.say("📦 Bạn chưa sở hữu card nào hợp lệ.").await?;
                return Ok(());
            }

            owned_cards.sort_by(|a, b| b.rarity.cmp(&a.rarity).then_with(|| a.name.cmp(b.name)));

            let total_cards = owned_cards.len();
            let total_pages = (total_cards + 24) / 25;
            let mut page = 0usize;
            let owner_name = ctx.author().display_name().to_string();

            let make_list_embed = |p: usize| {
                CreateEmbed::new()
                    .title(format!("📦 Inventory của {owner_name}"))
                    .description("Chọn một card bên dưới để xem ảnh.")
                    .color(0x4FC3F7)
                    .footer(CreateEmbedFooter::new(format!(
                        "Trang {}/{total_pages} • Tổng số card: {total_cards}",
                        p + 1
                    )))
            };

            let mut current_embed = make_list_embed(page);
            let mut components = build_inventory_components(&owned_cards, page, total_pages);

            let handle = ctx
                .send(
                    poise::CreateReply::default()
                        .embed(current_embed.clone())
                        .components(components.clone()),
                )
                .await?;

            let message = handle.message().await?;

            let mut collector = ComponentInteractionCollector::new(ctx.serenity_context())
                .message_id(message.id)
                .timeout(Duration::from_secs(300))
                .stream();

            while let Some(interaction) = collector.next().await {
                match &interaction.data.kind {
                    ComponentInteractionDataKind::StringSelect { values } => {
                        if let Some(card_id) = values.first() {
                            if let Some(card) = find_card(card_id) {
                                current_embed = CreateEmbed::new()
                                    .title(card.name)
                                    .description(format!(
                                        "{}\n{}",
                                        rarity_label(card.rarity),
                                        card.character
                                    ))
                                    .color(DEFAULT_EMBED_COLOR)
                                    .image(card.image)
                                    .footer(CreateEmbedFooter::new(format!(
                                        "Trang {}/{total_pages} • Tổng số card: {total_cards}",
                                        page + 1
                                    )));
                            }
                        }
                    }
                    ComponentInteractionDataKind::Button => {
                        match interaction.data.custom_id.as_str() {
                            "inv_prev" => {
                                page = if page == 0 { total_pages - 1 } else { page - 1 };
                                components = build_inventory_components(&owned_cards, page, total_pages);
                                current_embed = make_list_embed(page);
                            }
                            "inv_next" => {
                                page = (page + 1) % total_pages;
                                components = build_inventory_components(&owned_cards, page, total_pages);
                                current_embed = make_list_embed(page);
                            }
                            _ => continue,
                        }
                    }
                    _ => continue,
                }

                let response = CreateInteractionResponse::UpdateMessage(
                    CreateInteractionResponseMessage::new()
                        .embed(current_embed.clone())
                        .components(components.clone()),
                );
                let _ = interaction
                    .create_response(ctx.serenity_context(), response)
                    .await;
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

            ctx.defer().await?;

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

            ctx.defer().await?;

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
                    .and_then(|m| guild.member_highest_role(m))
                    .map(|r| r.position);
    
                let target_pos = guild
                    .member_highest_role(target)
                    .map(|r| r.position)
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
