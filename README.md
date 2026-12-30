<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="brand/entopia-on-dark.svg">
    <img src="brand/entopia-on-light.svg" alt="Entopia" height="72">
  </picture>
</h1>

[Download for Windows or Mac](https://nivash-devs.github.io/yc/)

A private assistant that has read your files. Ask it anything about them, or let it draft your replies and mails. You choose in the setup. Either its own AI runs on your computer, for free, without internet and with nothing uploaded, or a bigger AI like ChatGPT runs it and sees the parts of your files it needs.

## What it does

- Reads PDFs, scans, photos, screenshots, Word, PowerPoint, Excel, CSV, web pages, saved mails, chats exported from WhatsApp, Telegram and Instagram and text files
- Keeps real conversations, so you can say "make it shorter" or "and what about March"
- Answers with its sources and shows the real page, so you can check it
- Shows your pictures right in the chat. It finds them by the text in them, their name, folder or date
- Writes the reply where you type. Click into the reply box in WhatsApp, Gmail or another app and tap the left Alt key, or the left Option key on a Mac. It reads the message on the screen and writes the reply right there, with the facts from your files
- Listens. Hold the right Alt key anywhere, or the right Option key on a Mac, and say as many things as you want in one sentence, like "open Chrome, any meetings on WhatsApp today, and when does the lease end". It does them in order. Or just "open Chrome", "summarize my recent WhatsApp messages", "tell me my recent emails" or "tell her yes, but only after 8". It shows the answer in a small drawer, your chats as cards with their pictures, and opens any app, website, folder or file you name, also "on my second monitor". Your voice never leaves the computer
- Searches the web and uses websites with Entopia for Chrome, in a tab behind yours. Say "find me running shoes under 2000 on Flipkart" or "open GitHub and go to the pricing page". It decides by itself when a question belongs on the web. Buttons that send, pay, order, delete or sign in are always left to you
- Lends that browser to Claude, ChatGPT, Gemini CLI and Grok Build, if you press Connect
- Runs on a bigger AI if you pick one. ChatGPT works with your own sign-in, Claude, Gemini, Grok, DeepSeek and Kimi with a key. The one you pick answers, writes the replies and keeps the notes, and gets the parts of your files and chats it needs for that. The search still runs on your computer. A Google account can't stay connected then, because Google does not let apps pass mails on. None of the six is tested with a real account yet
- Drafts replies, mails and posts with the right details from your files, in your own style
- Gets to know you. It writes notes about your people, projects and plans while the computer is plugged in and you are away. You can read, change and delete all of it
- Reads your chats and mail with one button for each app, "Read my WhatsApp" and so on. It needs no password and no login, it reads what the app shows on your screen. One click opens the app if it is closed and reads every chat you have read yourself. You can also pick the chats. On Windows WhatsApp and Slack stay behind your other windows, so you can go on working
  - WhatsApp, Teams, Slack, Telegram, Gmail and Outlook are gone through by themselves
  - Discord, Instagram and Signal are read while you open and scroll through the chats
  - On a Mac WhatsApp and Messages are read straight from their files
- Keeps up with new messages in WhatsApp and Slack behind your other windows on Windows, and catches up on the rest while you are away. Every app has a switch
- Finds your files by itself, so there are no folders to pick. You can leave out the ones it should not read. System folders, junk that programs leave behind and files that look like password lists are skipped
- Knows what is in your folders, videos and other files it cannot read included
- Writes the replies before you ask. In the morning it says who is waiting, with the answer ready to check. One button puts it into the chat, and you press send. If only you know the answer, it asks you first
- Reads Gmail, Google Calendar and Google Drive in one of two ways
  - Straight from Google. Entopia asks Google itself, may only read, and no one stands in between
  - Through the Claude or ChatGPT you pay for. Entopia starts their own program with your own sign-in and allows only tools that read. What is read goes through Anthropic or OpenAI. ChatGPT is not tested yet
- Knows your calendar from Google, Outlook, iCloud or the Mac, so it can tell you if you are free
- Locks everything it saved with a key that only your user account on this computer has. You can forget one chat, one app or everything
- Tells you when a new version is out and installs it with one click
- Notices new, changed and deleted files by itself

| Shortcut | Windows | Mac |
|---|---|---|
| Open it from anywhere | `Ctrl Shift Space` | `Cmd Shift Space` |
| Write a reply where the cursor is | left `Alt` | left `Option` |
| Open the drawer to say what to write, sum up a page or fix your text | right `Alt` | right `Option` |
| Talk to it | hold right `Alt` | hold right `Option` |
| Draft a reply to the message you copied | `Ctrl Alt R` | `Cmd Option R` |

It never sends a message by itself.

It counts how often it is used, without your name, files, chats or questions. It tells you first, and you can switch that off. The [privacy page](https://nivash-devs.github.io/yc/privacy.html) lists everything it sends. Builds you make yourself count nothing.

## Run it

You need [Node](https://nodejs.org) and [Rust](https://rustup.rs). Windows also needs the Microsoft C++ Build Tools, a Mac needs the Xcode command line tools.

```
npm install
npm start
```

After you choose to keep everything on your computer, it downloads its AI models by itself, about 5.3 GB. A computer with less than 12 GB of memory gets the smaller, faster AI, about 3.5 GB. On mobile data it asks first, and if the connection drops it goes on where it stopped. After that it works offline. With a bigger AI it only downloads the 0.6 GB for the search.

It runs on 64-bit Windows 10 or 11 and on Macs with Apple silicon. 16 GB of memory is recommended.

## Build an installer

```
npm run setup
npm run tauri build
```

The installers are not signed with a paid certificate yet. Windows shows a warning on the first start, choose More info and then Run anyway. On a Mac, open it once, then allow it in System Settings under Privacy & Security.

## Test it

```
cd src-tauri
cargo test
cargo run --release --example check -- ../testdata
```

The first command tests file reading and the index. The second one asks the questions in `testdata/questions.json` and scores the answers. Point it at your own folder with a `files` folder and a `questions.json` to test on your own documents. Everything in `testdata` is made up.

## How it works

| Part | Where |
|---|---|
| Reading and splitting files | `src-tauri/src/extract.rs`, `ocr.rs` |
| Index | `src-tauri/src/db.rs`, SQLite with FTS5 and embeddings |
| Keeping the index fresh | `src-tauri/src/core.rs` |
| Search | `src-tauri/src/search.rs` |
| Conversations and drafting | `src-tauri/src/chat.rs` |
| The shortcuts and the drawer | `src-tauri/src/magic` |
| Reading chats and mail | `src-tauri/src/apps` |
| Replies that are ready | `src-tauri/src/ready.rs` |
| Calendar | `src-tauri/src/calendar.rs` |
| Google, Claude and ChatGPT accounts | `src-tauri/src/connect` |
| ChatGPT, Claude, Gemini, Grok, DeepSeek and Kimi | `src-tauri/src/outside.rs` |
| Locking what is saved | `src-tauri/src/lock.rs` |
| New versions | `src-tauri/src/update.rs` |
| Notes about the user | `src-tauri/src/memory.rs` |
| Questions about folders | `src-tauri/src/library.rs` |
| Running the models | `src-tauri/src/engine.rs`, llama.cpp |
| Screen | `src` |

Licences of the bundled parts are in `licenses` and in the `engine` folder that setup creates.

Gemma 4 E2B writes, with a small helper model that guesses its next words so it answers faster. Under Speed you can switch to Gemma 4 E4B, which writes a little better and needs a stronger computer. Qwen3 Embedding 0.6B does the search by meaning. Parakeet TDT 0.6B v3 by NVIDIA (CC BY 4.0) writes down what you say, run by whisper.cpp. It is only downloaded once you want to talk.
