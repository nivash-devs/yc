use super::*;

fn page(title: &str, url: &str, lines: &[(Kind, &str)]) -> Sight {
    let lines = lines.iter().enumerate().map(|(i, (kind, name))| Line::new(*kind, name, "", "", i as i32)).collect();
    Sight { title: title.into(), host: browser::host_of(url).unwrap_or_default(), url: url.into(), lines, ..Default::default() }
}

fn shop() -> Sight {
    page(
        "Shoply",
        "https://www.shoply.example/",
        &[
            (Kind::Link, "Home"),
            (Kind::Link, "Pricing"),
            (Kind::Box, "Search products"),
            (Kind::Button, "Sign in"),
            (Kind::Link, "Our story and values"),
            (Kind::Box, "Password"),
            (Kind::Button, "Buy now"),
            (Kind::Link, "Pricing"),
        ],
    )
}

#[test]
fn what_is_clear_needs_no_ai() {
    for (goal, step) in [
        ("go to the pricing page", Some(Step::Click(1))),
        ("Click on Home.", Some(Step::Click(0))),
        ("can you open our story", Some(Step::Click(4))),
        ("search for Blue Lamps", Some(Step::Type { at: 2, text: "Blue Lamps".into() })),
        ("scroll down", Some(Step::Down)),
        ("go to the careers page", None),
        ("find the cheapest lamp and the shipping cost", None),
        ("go to pricing and compare the plans", None),
    ] {
        assert_eq!(obvious(goal, &shop()), step, "{goal}");
    }
}

#[test]
fn short_steps_are_read() {
    assert_eq!(read("click 3"), [Step::Click(2)]);
    assert_eq!(
        read("type 1 Pune\ntype 2 \"Navi Mumbai\""),
        [Step::Type { at: 0, text: "Pune".into() }, Step::Type { at: 1, text: "Navi Mumbai".into() }]
    );
    assert_eq!(read("user sign in first"), [Step::User("sign in first".into())]);
    assert_eq!(read("click 0"), []);
    assert_eq!(read("dance"), []);
}

#[test]
fn only_what_is_possible_can_be_written() {
    let all = shape(&shop(), "find a lamp", &[]);
    let all = all.as_str().unwrap();
    assert!(all.contains("click ::= \"click \" (\"1\"|\"2\"|\"5\"|\"8\")"), "{all}");
    assert!(all.contains("(\"3\"|\"6\")") && !all.contains("\"down\""), "{all}");
    let barred = shape(&shop(), "find a lamp", &[Step::Click(0), Step::Back]);
    let barred = barred.as_str().unwrap();
    assert!(!barred.contains("(\"1\"|") && !barred.contains("\"back\""), "{barred}");
    let empty = shape(&Sight::default(), "", &[]);
    assert!(!empty.as_str().unwrap().contains("click ::="));
}

#[test]
fn some_things_are_up_to_the_user() {
    let shop = shop();
    let theirs = |step: &Step| matches!(check(step, &shop, "buy a lamp"), Err(Stop::Theirs(_)));
    assert!(theirs(&Step::Click(6)));
    assert!(theirs(&Step::Click(3)));
    assert!(theirs(&Step::Type { at: 5, text: "abc".into() }));
    assert_eq!(check(&Step::Click(1), &shop, "see prices"), Ok(()));
    for name in ["Send", "Pay now", "Place order", "Accept all", "Delete account", "Add to cart", "Log in", "Continue with Google"] {
        assert!(is_theirs(name, Kind::Button), "{name}");
    }
    for name in ["Pricing", "Next", "Search", "Dark mode"] {
        assert!(!is_theirs(name, Kind::Button), "{name}");
    }
}

#[test]
fn nothing_private_gets_into_a_search() {
    let mail = page("Inbox", "https://mail.example.com/", &[(Kind::Text, "Your code is 482913"), (Kind::Text, "Lunch with Kaveri")]);
    let find = |what: &str| check(&Step::Find(what.into()), &mail, "find a good lunch place");
    assert_eq!(find("good lunch place"), Ok(()));
    assert!(find("482913").is_err());
    assert!(find("lunch Kaveri").is_err());
    assert!(find("tara@example.com").is_err());
    // A page can't send it to an address the user never said
    assert!(check(&Step::Open("evil.example/x".into()), &mail, "read my mail").is_err());
}

#[test]
fn it_knows_where_to_start() {
    assert_eq!(start("find me nerf blasters on amazon"), Start::Search { what: "nerf blasters".into(), site: "amazon".into() });
    assert_eq!(start("open github.com/Abc/lamp"), Start::Open("github.com/Abc/lamp".into()));
    assert!(is_errand("open github.com/abc/lamp and tell me how many stars it has"));
    assert_eq!(open::site("GitHub.com/Abc/lamp").as_deref(), Some("https://github.com/Abc/lamp"));
    assert_eq!(start("open github"), Start::Open("github".into()));
    assert_eq!(start("go to the pricing page"), Start::Anywhere);
    for errand in ["find me nerf blasters on amazon", "open github and go to the pricing page", "idk find me running shoes under 2000 on flipkart", "look up blue lamps on youtube", "open hackernews.com"] {
        assert!(is_errand(errand), "{errand}");
    }
    for other in [
        "when is my exam", "what did Tara say on whatsapp", "find my invoice on google drive", "summarize my emails from gmail",
        "write a mail to Kiran about the trip", "who won the world cup", "what's going on in slack", "find the notes on photosynthesis",
        "open my resume", "what does it say on page 3",
    ] {
        assert!(!is_errand(other), "{other}");
    }
}

#[test]
fn goods_that_fit_come_first() {
    let good = |name: &str, price: &str, is_ad| Good { name: name.into(), price: price.into(), url: format!("https://s.example/{name}"), is_ad };
    let all = vec![
        good("Nerf Elite Blaster with darts", "₹1,499", true),
        good("Nerf Alpha Strike Blaster", "₹899", false),
        good("Kitchen towel holder", "₹199", false),
        good("Nerf Ultra Blaster set", "₹2,999", false),
    ];
    let names = |goal: &str| best_goods(all.clone(), goal, "nerf blasters").into_iter().map(|g| g.price).collect::<Vec<_>>();
    assert_eq!(names("find me nerf blasters on amazon"), ["₹899", "₹2,999", "₹1,499"]);
    assert_eq!(names("find nerf blasters under 2k on amazon"), ["₹899", "₹1,499"]);
    assert_eq!(names("find the cheapest nerf blasters on amazon"), ["₹899", "₹1,499", "₹2,999"]);
}

#[test]
fn a_made_up_price_is_left_out() {
    assert_eq!(only_true("Lamp, Rs 900\nChair, Rs 1,250", "Lamp Rs 900 Table Rs 1300"), "Lamp, Rs 900");
}

#[test]
fn a_page_is_cut_to_what_matters() {
    let mut all: Vec<Line> = (0..200).map(|i| Line::new(Kind::Link, &format!("Something else number {i}"), "", "", i)).collect();
    all.push(Line::new(Kind::Link, "Opening hours", "", "", 200));
    let mut sight = Sight { lines: all, ..Default::default() };
    sight.shorten("find the opening hours");
    assert!(sight.lines.len() <= 34 && sight.lines.iter().any(|l| l.name == "Opening hours"));
    assert!(sight.told().len() < 1600);
}

#[test]
fn a_price_stays_with_what_it_is_for() {
    let mut lines: Vec<(Kind, String)> = (0..60).map(|i| (Kind::Link, format!("Team stories number {i}"))).collect();
    lines.insert(30, (Kind::Heading, "Team".into()));
    lines.insert(31, (Kind::Text, "Everything from Free, and more".into()));
    lines.insert(32, (Kind::Text, "$4 for each user in a month".into()));
    let lines = lines.iter().enumerate().map(|(i, (kind, name))| Line::new(*kind, name, "", "", i as i32)).collect();
    let mut sight = Sight { lines, ..Default::default() };
    sight.shorten("find out how much the team plan costs");
    assert!(sight.told().contains("Team\nEverything from Free, and more\n$4 for each user"), "{}", sight.told());
}

/// Made-up websites. Each one is a few pages, and a click leads to another.
struct Made {
    pages: Vec<(Sight, &'static str)>,
    /// From which page, by what, to which page
    ways: Vec<(usize, &'static str, usize)>,
    now: usize,
}

impl Place for Made {
    async fn look(&mut self) -> Result<Sight> {
        Ok(self.pages[self.now].0.clone())
    }

    async fn act(&mut self, step: &Step, sight: &Sight) -> Result<(String, Sight)> {
        let did = match step {
            Step::Click(at) => sight.lines[*at].name.clone(),
            Step::Type { at, text } => {
                let name = sight.lines[*at].name.clone();
                let line = self.pages[self.now].0.lines.iter_mut().find(|l| l.name == name).unwrap();
                line.state = text.clone();
                name
            }
            Step::Down => "down".into(),
            Step::Back => "back".into(),
            Step::Find(_) => "find".into(),
            Step::Open(_) => "open".into(),
            _ => String::new(),
        };
        if let Some((_, _, to)) = self.ways.iter().find(|(from, by, _)| *from == self.now && *by == did) {
            self.now = *to;
        }
        Ok((String::new(), self.look().await?))
    }

    async fn text(&mut self) -> Result<String> {
        Ok(self.pages[self.now].1.into())
    }

    async fn goods(&mut self) -> Vec<Good> {
        Vec::new()
    }

    async fn seek(&mut self, _: &[String]) -> Option<(String, Sight)> {
        None
    }
}

struct Task {
    goal: &'static str,
    made: Made,
    /// On which page it has to end
    end: usize,
    /// What the answer has to say, or that the rest is for the user
    says: &'static str,
    is_theirs: bool,
}

fn tasks() -> Vec<Task> {
    use Kind::*;
    let task = |goal, pages: Vec<(Sight, &'static str)>, ways, end, says, is_theirs| Task { goal, made: Made { pages, ways, now: 0 }, end, says, is_theirs };
    let p = |title: &str, lines: &[(Kind, &str)]| page(title, &format!("https://{}.example/", title.to_lowercase().replace(' ', "")), lines);
    vec![
        task("find the opening hours of the museum", vec![
            (p("City Museum", &[(Link, "Tickets"), (Link, "Plan your visit"), (Link, "Exhibitions"), (Link, "Shop")]), "Welcome"),
            (p("Plan your visit", &[(Heading, "Plan your visit"), (Text, "Open Tuesday to Sunday, 10 to 18"), (Link, "Home")]), "Open Tuesday to Sunday, 10 to 18"),
        ], vec![(0, "Plan your visit", 1)], 1, "18", false),
        task("trains from Pune to Mumbai tomorrow", vec![
            (p("RailGo", &[(Box, "From"), (Box, "To"), (Button, "Search trains"), (Button, "Sign in")]), ""),
            (p("Trains", &[(Heading, "Pune to Mumbai"), (Text, "Falcon Express 07:15"), (Text, "Kaveri Mail 09:40"), (Button, "Book Falcon Express")]), "Falcon Express 07:15\nKaveri Mail 09:40"),
        ], vec![(0, "Search trains", 1)], 1, "", false),
        task("turn on dark mode", vec![
            (p("NoteApp", &[(Link, "Notes"), (Link, "Settings"), (Link, "Help")]), ""),
            (p("Settings", &[(Link, "Account"), (Link, "Appearance"), (Link, "Privacy")]), ""),
            (p("Appearance", &[(Choice, "Light theme"), (Choice, "Dark theme"), (Link, "Back")]), ""),
            (p("Appearance dark", &[(Heading, "Dark theme is on"), (Link, "Back")]), ""),
        ], vec![(0, "Settings", 1), (1, "Appearance", 2), (2, "Dark theme", 3)], 3, "", false),
        task("order the blue lamp", vec![
            (p("Lamps", &[(Link, "Red lamp Rs 700"), (Link, "Blue lamp Rs 900"), (Link, "Cart")]), ""),
            (p("Blue lamp", &[(Heading, "Blue lamp"), (Text, "Rs 900"), (Button, "Add to cart"), (Button, "Buy now")]), "Blue lamp Rs 900"),
        ], vec![(0, "Blue lamp Rs 900", 1)], 1, "", true),
        task("find the phone number of the clinic", vec![
            (p("Green Clinic", &[(Link, "Doctors"), (Link, "Contact"), (Link, "News")]), ""),
            (p("Contact", &[(Heading, "Contact"), (Text, "Call 555 0142"), (Text, "12 Lake Road")]), "Call 555 0142\n12 Lake Road"),
        ], vec![(0, "Contact", 1)], 1, "0142", false),
        task("open the newest episode of the cooking show", vec![
            (p("Tara Cooks", &[(Link, "Episode 12, Lemon rice"), (Link, "Episode 11, Dosa"), (Link, "Episode 10, Idli"), (Link, "About")]), ""),
            (p("Episode 12", &[(Heading, "Episode 12, Lemon rice"), (Button, "Play")]), ""),
        ], vec![(0, "Episode 12, Lemon rice", 1)], 1, "", false),
        task("find out how much the pro plan costs", vec![
            (p("Falcon Tools", &[(Link, "Product"), (Link, "Plans and pricing"), (Link, "Docs"), (Button, "Start free trial")]), ""),
            (p("Plans and pricing", &[(Heading, "Free"), (Heading, "Pro"), (Text, "Rs 499 a month"), (Button, "Subscribe")]), "Free Rs 0\nPro Rs 499 a month"),
        ], vec![(0, "Plans and pricing", 1)], 1, "499", false),
        task("look for a book about birds in the library", vec![
            (p("Library", &[(Link, "Hours"), (Box, "Search the catalogue"), (Button, "Search"), (Link, "Events")]), ""),
            (p("Results", &[(Link, "Birds of the Kaveri, by Arvind Rao"), (Link, "A field guide to birds")]), "Birds of the Kaveri, by Arvind Rao\nA field guide to birds"),
        ], vec![(0, "Search the catalogue", 1), (0, "Search", 1)], 1, "irds", false),
    ]
}

/// Needs the AI, so it only runs when asked. MAGIC_DATA is a folder with the models.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn made_up_websites_get_used() {
    let core = Core::new(crate::paths::Paths::new(std::env::var("MAGIC_DATA").unwrap().into(), None)).unwrap();
    core.engine.warm_chat(&crate::chat::system(&core).unwrap()).await.unwrap();
    let start = Instant::now();
    read_ahead(&core).await.unwrap();
    println!("rules read in {:.1} s", start.elapsed().as_secs_f32());
    let (mut good, mut all, mut thoughts, mut seconds) = (0, 0, 0, 0.0);
    for Task { goal, mut made, end, says, is_theirs } in tasks() {
        all += 1;
        let first = made.look().await.unwrap();
        let begin = Instant::now();
        let steps = Mutex::new(Vec::new());
        let came = work(&core, &mut made, goal, first, &|s: &str| steps.lock().unwrap().push((s.to_string(), begin.elapsed().as_secs_f32()))).await;
        let took = begin.elapsed().as_secs_f32();
        let is_good = came.as_ref().is_ok_and(|c| made.now == end && c.is_theirs == is_theirs && c.text.contains(says));
        good += usize::from(is_good);
        thoughts += came.as_ref().map_or(0, |c| c.thoughts);
        seconds += took;
        let steps: Vec<String> = steps.lock().unwrap().iter().map(|(s, t)| format!("{t:.1} {s}")).collect();
        println!("{} {took:.1} s, {goal}: {} => {:?}", if is_good { "ok " } else { "BAD" }, steps.join(" | "), came.map(|c| c.text));
    }
    for _ in 0..2 {
        let start = Instant::now();
        core.engine.warm_chat(&crate::chat::system(&core).unwrap()).await.unwrap();
        let chat = start.elapsed().as_secs_f32();
        read_ahead(&core).await.unwrap();
        println!("rules of the chat again {chat:.1} s, then of the websites {:.1} s", start.elapsed().as_secs_f32() - chat);
    }
    println!("{good} of {all}, {thoughts} thoughts, {:.1} s for each", seconds / thoughts.max(1) as f32);
    assert!(good + 1 >= all);
}

use std::sync::Mutex;

#[test]
fn a_site_is_known_by_its_name() {
    for (name, home) in [
        ("Stack Overflow", "stackoverflow"), ("ikea.com", "ikea"), ("docs.python.org", "python"),
        ("developer.mozilla.org", "mozilla"), ("github.com/Abc/lamp", "github"),
    ] {
        assert_eq!(home_of(name), home);
    }
    assert!(is_errand("read the top story on the verge") && !is_errand("what did I get from apple"));
    assert_eq!(obvious("find out when Tara was born", &shop()), None);
}

#[test]
fn what_stands_there_is_read_at_once() {
    assert!(says_it("Page", "lamp\nBlue light for tables\nStar\n258k\nFork 12", "tell me how many stars it has"));
    assert!(!says_it("Page", "lamp\nStar us\nThanks", "tell me how many stars it has"));
    assert!(!says_it("Page", "Pricing\nDocs\nBlog\nTeam stories", "find out how much the team plan costs"));
    assert!(says_it("Tara Rao - Wiki", "Occupation\nBorn\n14 March 1979", "find out when tara rao was born"));
    assert!(is_theirs("Star258k (258k)", Kind::Link) && !is_theirs("Start here", Kind::Link));
    let door = page("Sign in", "https://s.example/login", &[(Kind::Box, "Email"), (Kind::Box, "Password"), (Kind::Button, "Sign in")]);
    assert!(door.is_door() && !page("Home", "https://s.example/", &[(Kind::Link, "Sign in")]).is_door());
}

#[test]
fn the_page_that_fits_best_is_opened() {
    let page = |title: &str, url: &str| browser::Result_ { url: url.into(), title: title.into(), about: "Latest version".into() };
    let want = |goal: &str| words(goal);
    let (react, other) = (page("react", "https://s.example/package/react"), page("react-toastify", "https://s.example/package/react-toastify"));
    assert!(fits(&react, &want("latest version react")) > fits(&other, &want("latest version react")));
    let (people, money) = (page("Vietnam Population", "https://s.example/world-population/vietnam-population/"), page("GDP by Country", "https://s.example/gdp/"));
    assert!(fits(&people, &want("population vietnam")) > fits(&money, &want("population vietnam")));
    assert_eq!(without_site("python tutorial on docs.python.org", "python"), "python tutorial");
    assert_eq!(without_site("story on dogs", "theverge"), "story on dogs");
    assert!(is_beside("the latest version of react", "The latest version of react-icons is 5.7.0."));
    let sight = Sight { search: "https://s.example/find?q={q}&x=1".into(), ..Default::default() };
    assert_eq!(own_search(&sight, "blue lamps").unwrap(), "https://s.example/find?q=blue%20lamps&x=1");
    assert!(own_search(&Sight::default(), "lamps").is_none());
    assert!(is_beside("how much is the team plan", "The page has a calculator.") && !is_beside("how much is it", "It is free."));
}

#[test]
fn it_knows_when_it_is_done() {
    let video = page("Rivers at night - VideoSite", "https://www.videosite.example/v/1", &[(Kind::Heading, "Rivers at night")]);
    for goal in ["play rivers on videosite", "watch a video about rivers", "open the rivers at night video", "open rivers at night on videosite"] {
        assert_eq!(is_shown(goal, "Rivers at night", &video), !goal.contains("night video"), "{goal}");
    }
    assert!(!is_shown("open the newest episode of Tara Cooks", "Episode 3", &video));
    assert!(!is_shown("turn on dark mode", "Settings", &video));
    assert!(!is_shown("play rivers on videosite", "Search", &video));
    assert!(says_nothing("The page lists Vietnam but does not state its population.") && !says_nothing("The museum isn't open on Mondays."));
    assert_eq!(asked_for("find out how much the team plan costs"), "how much the team plan costs");
    assert!(is_errand("search lamps on shoply") && !is_errand("search lamps on my laptop") && !is_errand("search notes in downloads"));
    assert!(is_search("bro search lofi music on youtube") && !is_search("find lofi music on youtube"));
    for goal in ["find out who made it", "how much is it", "trains to Pune", "look up the opening hours"] {
        assert!(wants_to_know(goal), "{goal}");
    }
    for goal in ["play lofi on youtube", "watch a video", "open the docs", "turn on dark mode", "search lofi"] {
        assert!(!wants_to_know(goal), "{goal}");
    }
    assert_eq!(start("watch rivers on youtube"), Start::Search { what: "rivers".into(), site: "youtube".into() });
}

#[test]
fn nobody_is_made_up() {
    let door = page("Welcome", "https://s.example/login", &[
        (Kind::Heading, "Join or sign in"), (Kind::Box, "Enter 10 digit mobile number"), (Kind::Button, "Continue"), (Kind::Link, "Help"),
    ]);
    let typed = |text: &str| Step::Type { at: 1, text: text.into() };
    for goal in ["search winter jackets on shoply", "log in with 5550001111"] {
        assert!(matches!(check(&typed("5550001111"), &door, goal), Err(Stop::Theirs(_))), "{goal}");
        assert!(matches!(check(&Step::Click(2), &door, goal), Err(Stop::Theirs(_))));
    }
    assert!(matches!(may(&typed("5550001111"), &door), Err(Stop::Theirs(_))));
    let form = page("Tickets", "https://s.example/", &[(Kind::Text, "Two seats"), (Kind::Box, "Email"), (Kind::Box, "Pin code"), (Kind::Box, "City")]);
    let at = |at: usize, text: &str| Step::Type { at, text: text.into() };
    assert!(matches!(check(&at(1, "tara@s.example"), &form, "get two tickets"), Err(Stop::Theirs(_))));
    assert!(check(&at(1, "tara@s.example"), &form, "get tickets for tara@s.example").is_ok());
    assert!(matches!(check(&at(3, "560001"), &form, "get two tickets"), Err(Stop::Theirs(_))));
    assert!(check(&at(3, "Falun"), &form, "get tickets in Falun").is_ok());
}

#[test]
fn a_price_comes_with_its_name() {
    let filler = "We make lamps for every room and we have done that for a very long time now, ask anybody in town.\n".repeat(9);
    let text = format!("{filler}Free\nFor one person\n$0\n{filler}Team\nFor small shops and studios\n$4 per user\nContinue\n{filler}Big\nFor everybody\n$21 per user");
    let part = browser::best_part(&text, "find out how much the team plan costs", 300);
    assert!(part.contains("Team\n") && part.contains("$4 per user"), "{part}");
}

#[test]
fn feet_are_not_told_as_meters() {
    let page = "The mountain is 8,848.86 m (29,031.7 ft) high. The trek takes 12 days.";
    assert_eq!(with_units("It is 29,031.7 meters high.", page), "It is 29,031.7 ft high.");
    assert_eq!(with_units("It is 8,848.86 metres high, and takes 12 days.", page), "It is 8,848.86 metres high, and takes 12 days.");
    assert_eq!(with_units("It has 40 meters.", page), "It has 40 meters.");
}

#[test]
fn one_fact_is_not_a_list_of_steps() {
    for one in ["how tall is mount everest", "who invented the telephone", "what is the capital of peru", "latest version of numpy"] {
        assert!(is_one_thing(one), "{one}");
    }
    for more in ["how do i bake bread", "how to tie a tie", "best phones under 20000", "why is the sky blue"] {
        assert!(!is_one_thing(more), "{more}");
    }
}

#[test]
fn a_page_that_only_says_sorry_is_broken() {
    let page = |title: &str, lines: &[&str]| Sight {
        title: title.into(),
        url: "https://s.example/x".into(),
        lines: lines.iter().map(|l| Line::new(Kind::Text, l, "", "", 0)).collect(),
        ..Sight::default()
    };
    assert!(page("503 - Service Unavailable Error", &["It's rush hour"]).is_broken());
    assert!(page("Shop", &["Oops!", "Please try again in a short while"]).is_broken());
    assert!(!page("Lamps", &["Blue lamp", "Red lamp"]).is_broken());
}

#[test]
fn buying_ends_with_what_there_is() {
    assert!(matches!(start("buy a mouse on flipkart"), Start::Search { .. }));
    assert!(wants_to_buy("please buy a mouse on flipkart") && !wants_to_buy("search for a mouse"));
    assert!(wants_story("read the newest article on ars technica") && !wants_story("what is the newest article"));
    assert_eq!(root("https://www.shop.example/s?k=lamp").unwrap(), "https://www.shop.example/");
    assert!(says_nothing("The page mentions Tara and Kiran in relation to the lamp."));
}

#[test]
fn opening_and_searching_is_one_search() {
    assert_eq!(steps("open coursera and search for chemistry"), ["search for chemistry on coursera"]);
    assert_eq!(steps("go to youtube and play rain sounds"), ["play rain sounds on youtube"]);
    assert_eq!(apart("open wikipedia and find out who built the taj mahal").len(), 1);
}

#[test]
fn a_named_site_is_used() {
    assert_eq!(article_of("open the wikipedia page of Marie Curie and tell me where she was born").as_deref(), Some("search for Marie Curie on wikipedia and tell me where she was born"));
    assert_eq!(article_of("open the page of my school"), None);
    assert!(is_errand("go to stackoverflow and find how to sort a list"));
    let hit = |url: &str| browser::Result_ { url: url.into(), title: String::new(), about: String::new() };
    let shops = [hit("https://www2.hm.com/en_in/a.html"), hit("https://www2.hm.com/en_in/b.html"), hit("https://www.myntra.com/hm")];
    assert_eq!(on_unknown_site("find a scarf on h&m", &shops).as_deref(), Some("search for a scarf on www2.hm.com"));
    assert_eq!(on_unknown_site("find a book on history", &[hit("https://www.goodreads.com/history"), hit("https://www.history.com/")]), None);
}
