//! Scores search and answers on a folder of files with known answers.
//!
//!     cargo run --release --example check -- <folder> [part/parts] [fast|smart]
//!
//! The folder holds `files` and `questions.json`. The index is kept between runs.
//! A part like 1/3 runs every third question. Use `search` in its place to score only the search, which is quick.
use entopia_lib::{chat, core::Core, models, models::Mind, paths::Paths};
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Deserialize)]
struct Question {
    question: String,
    /// Empty when the files do not contain the answer
    file: Option<String>,
    page: Option<u32>,
    /// Every entry must be in the answer. A | separates accepted spellings.
    answer: Vec<String>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = PathBuf::from(args.first().expect("pass the test folder")).canonicalize()?;
    let (part, parts) = match args.get(1).and_then(|p| p.split_once('/')) {
        Some((a, b)) => (a.parse::<usize>()?, b.parse::<usize>()?),
        None => (1, 1),
    };
    let questions: Vec<Question> = serde_json::from_str(&std::fs::read_to_string(folder.join("questions.json"))?)?;
    let core = Core::new(Paths::new(folder.join(".index"), None))?;
    core.db.add_folder(&folder.join("files"))?;
    if let Some(mind) = args.iter().find_map(|a| Mind::by_id(a)) {
        core.use_mind(mind).await?;
    }
    println!("Model {}", core.mind().id);
    models::download_missing(&reqwest::Client::new(), &core.paths, Some(core.mind()), |_, _| {}).await?;

    let start = Instant::now();
    core.index_once(&|| {}).await?;
    core.engine.warm_embed().await?;
    let counts = core.db.counts()?;
    println!("Indexed {} files, {} passages in {:.0?}", counts.files, counts.embedded, start.elapsed());
    for problem in core.db.problems()? {
        println!("  Unreadable: {} ({})", problem.name, problem.error);
    }
    let answers = args.get(1).is_none_or(|a| a != "search");
    if answers {
        core.engine.warm_chat(&chat::system(&core)?).await?;
    }

    let (mut found, mut first, mut findable, mut right, mut total, mut shown) = (0, 0, 0, 0, 0, 0);
    for q in questions.iter().skip(part - 1).step_by(parts) {
        total += 1;
        let start = Instant::now();
        let prepared = chat::prepare(&core, &[], &q.question, "Thursday, 24 December 2026").await?;
        let searched = start.elapsed();
        let rank = q.file.as_ref().map(|file| {
            prepared.sources.iter().position(|h| h.name == *file && (q.page.is_none() || h.page == q.page))
        });
        if let Some(rank) = rank {
            findable += 1;
            found += rank.is_some() as usize;
            first += (rank == Some(0)) as usize;
        }
        let mut answer = String::new();
        let mut began = None;
        if answers {
            chat::reply(&core, &prepared, |text| {
                began.get_or_insert_with(|| start.elapsed());
                answer.push_str(text);
            })
            .await?;
        }
        let ok = match q.file {
            _ if !answers => q.file.is_none() || rank.flatten().is_some(),
            Some(_) => q.answer.iter().all(|a| a.split('|').any(|a| answer.to_lowercase().contains(&a.to_lowercase()))),
            None => answer.is_empty() || answer.contains("couldn't find"),
        };
        right += ok as usize;
        // Whether the user can open the page the answer came from
        let shows = chat::named_sources(&answer, &prepared.sources)
            .any(|h| Some(&h.name) == q.file.as_ref() && (q.page.is_none() || h.page == q.page));
        shown += shows as usize;
        println!(
            "{} {}\n     place {}  search {:.1?}  first word {:.1?}  all {:.1?}\n     {}",
            if ok { "ok  " } else { "MISS" },
            q.question,
            rank.map_or("-".into(), |r| r.map_or("not found".into(), |r| (r + 1).to_string())),
            searched,
            began.unwrap_or_default(),
            start.elapsed(),
            answer.trim().replace('\n', " / ")
        );
    }
    println!("\nRight page first {first}/{findable}, in the top five {found}/{findable}, right answers {right}/{total}, right page shown {shown}/{findable}");
    core.engine.shutdown();
    Ok(())
}
