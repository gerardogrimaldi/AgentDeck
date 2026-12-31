//! Installing the coding agents AgentDeck runs: what they are, each maker's own installer,
//! whether the program is there, and re-reading PATH after an install.

use crate::launch::which;
use std::path::{Path, PathBuf};

/// An agent (or the local model runner) AgentDeck can install for you.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setup {
    Claude,
    Codex,
    Antigravity,
    Gemini,
    Copilot,
    OpenCode,
    Ollama,
}

pub const ALL: [Setup; 7] = [
    Setup::Claude,
    Setup::Codex,
    Setup::Antigravity,
    Setup::Copilot,
    Setup::OpenCode,
    Setup::Gemini,
    Setup::Ollama,
];

/// AI tools AgentDeck does not install but can tell are there: (name, program).
pub const ALSO: [(&str, &str); 16] = [
    ("Aider", "aider"),
    ("Cursor CLI", "cursor-agent"),
    ("Amp", "amp"),
    ("Kiro CLI", "kiro-cli"),
    ("Qwen Code", "qwen"),
    ("Kimi CLI", "kimi"),
    ("Mistral Vibe", "vibe"),
    ("Grok CLI", "grok"),
    ("Goose", "goose"),
    ("Crush", "crush"),
    ("Cline", "cline"),
    ("Kilo Code", "kilo"),
    ("Droid (Factory)", "droid"),
    ("LM Studio", "lms"),
    ("llama.cpp", "llama-server"),
    ("llm", "llm"),
];

/// An agent "+" can start: its name, its program and its icon.
pub type NewAgent = (&'static str, &'static str, &'static str);

/// The coding agents "+" starts, those installed here: (name, program, icon). Claude Code is
/// always one of them.
pub fn installed_agents() -> Vec<NewAgent> {
    let known = [
        ("Claude Code", "claude", "claude"),
        ("Codex", "codex", "codex"),
        ("Antigravity", "agy", "antigravity"),
        ("Gemini", "gemini", "gemini"),
        ("Copilot", "copilot", "copilot"),
        ("OpenCode", "opencode", "opencode"),
    ];
    // (of the others, these run models: they are not agents to work with)
    let others = ALSO
        .iter()
        .filter(|(_, p)| !["lms", "llama-server", "llm"].contains(p))
        .map(|(n, p)| (*n, *p, "agent"));
    known
        .into_iter()
        .chain(others)
        .filter(|(_, p, _)| *p == "claude" || which(p, Path::new(".")).is_some())
        .collect()
}

/// Which of `ALSO` are installed here.
pub fn also_installed() -> Vec<(&'static str, bool)> {
    ALSO.iter()
        .map(|(name, program)| (*name, which(program, Path::new(".")).is_some()))
        .collect()
}

/// One way of installing: its name and the command as the maker's instructions give it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Method {
    pub name: &'static str,
    /// The program the command needs, when it may be missing from a PC.
    pub needs: Option<&'static str>,
    pub command: &'static str,
}

const fn script(command: &'static str) -> Method {
    Method {
        name: "Maker's installer",
        needs: None,
        command,
    }
}

const fn npm(command: &'static str) -> Method {
    Method {
        name: "npm",
        needs: Some("npm"),
        command,
    }
}

const fn winget(name: &'static str, command: &'static str) -> Method {
    Method {
        name,
        needs: Some("winget"),
        command,
    }
}

const fn brew(command: &'static str) -> Method {
    Method {
        name: "Homebrew",
        needs: Some("brew"),
        command,
    }
}

/// A way of signing in, or of starting it for the first time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignIn {
    pub name: &'static str,
    /// Arguments for the agent's program.
    pub args: &'static [&'static str],
    /// What to do in the console, when it doesn't say by itself.
    pub hint: &'static str,
}

const fn sign_in(name: &'static str, args: &'static [&'static str], hint: &'static str) -> SignIn {
    SignIn { name, args, hint }
}

impl Setup {
    pub fn name(self) -> &'static str {
        match self {
            Setup::Claude => "Claude Code",
            Setup::Codex => "Codex CLI",
            Setup::Antigravity => "Antigravity CLI",
            Setup::Gemini => "Gemini CLI",
            Setup::Copilot => "GitHub Copilot CLI",
            Setup::OpenCode => "OpenCode",
            Setup::Ollama => "Ollama",
        }
    }

    /// The agent run by this program ("claude", "agy"…).
    pub fn by_program(program: &str) -> Option<Setup> {
        ALL.into_iter().find(|a| a.program() == program)
    }

    pub fn program(self) -> &'static str {
        match self {
            Setup::Claude => "claude",
            Setup::Codex => "codex",
            Setup::Antigravity => "agy",
            Setup::Gemini => "gemini",
            Setup::Copilot => "copilot",
            Setup::OpenCode => "opencode",
            Setup::Ollama => "ollama",
        }
    }

    /// Who makes it, and what using it needs.
    pub fn about(self) -> &'static str {
        match self {
            Setup::Claude => "By Anthropic. Needs a paid Claude plan or API billing.",
            Setup::Codex => "By OpenAI. A ChatGPT plan or an API key.",
            Setup::Antigravity => "By Google. A Google account; replaces Gemini CLI for people.",
            Setup::Gemini => {
                "By Google. Now only for organisations with Code Assist, or an API key."
            }
            Setup::Copilot => "By GitHub. Needs a Copilot subscription.",
            Setup::OpenCode => "Open source. Works with many providers and local models.",
            Setup::Ollama => "Runs models on this PC, so Claude Code can work without a plan.",
        }
    }

    /// Every documented way of installing it on this system.
    fn all_methods(self) -> Vec<Method> {
        if cfg!(windows) {
            match self {
                Setup::Claude => vec![
                    script("irm https://claude.ai/install.ps1 | iex"),
                    winget("winget", "winget install Anthropic.ClaudeCode"),
                    npm("npm install -g @anthropic-ai/claude-code@latest"),
                ],
                Setup::Codex => vec![
                    script("irm https://chatgpt.com/codex/install.ps1 | iex"),
                    winget("winget (community)", "winget install OpenAI.Codex"),
                    npm("npm install -g @openai/codex"),
                ],
                Setup::Antigravity => vec![script(
                    "irm https://antigravity.google/cli/install.ps1 | iex",
                )],
                Setup::Gemini => vec![npm("npm install -g @google/gemini-cli")],
                Setup::Copilot => vec![
                    winget("winget", "winget install GitHub.Copilot"),
                    npm("npm install -g @github/copilot"),
                ],
                Setup::OpenCode => vec![npm("npm install -g @opencode/cli")],
                Setup::Ollama => vec![script("irm https://ollama.com/install.ps1 | iex")],
            }
        } else {
            match self {
                Setup::Claude => vec![
                    script("curl -fsSL https://claude.ai/install.sh | bash"),
                    brew("brew install --cask claude-code"),
                    npm("npm install -g @anthropic-ai/claude-code@latest"),
                ],
                Setup::Codex => vec![
                    script("curl -fsSL https://chatgpt.com/codex/install.sh | sh"),
                    brew("brew install --cask codex"),
                    npm("npm install -g @openai/codex"),
                ],
                Setup::Antigravity => vec![script(
                    "curl -fsSL https://antigravity.google/cli/install.sh | bash",
                )],
                Setup::Gemini => vec![
                    npm("npm install -g @google/gemini-cli"),
                    brew("brew install gemini-cli"),
                ],
                Setup::Copilot => vec![
                    script("curl -fsSL https://gh.io/copilot-install | bash"),
                    brew("brew install --cask copilot-cli"),
                    npm("npm install -g @github/copilot"),
                ],
                Setup::OpenCode => vec![
                    script("curl -fsSL https://opencode.ai/v2/install | bash"),
                    brew("brew install anomalyco/tap/opencode-v2"),
                    npm("npm install -g @opencode/cli"),
                ],
                Setup::Ollama => vec![script("curl -fsSL https://ollama.com/install.sh | sh")],
            }
        }
    }

    /// The ways that can run here: npm, winget and Homebrew only where they are installed.
    pub fn methods(self) -> Vec<Method> {
        self.all_methods()
            .into_iter()
            .filter(|m| m.needs.is_none_or(|p| which(p, Path::new(".")).is_some()))
            .collect()
    }

    /// What to install first when none of the ways can run here.
    pub fn missing(self) -> Option<&'static str> {
        self.all_methods().first().and_then(|m| m.needs)
    }

    pub fn sign_ins(self) -> Vec<SignIn> {
        match self {
            Setup::Claude => vec![
                sign_in("Sign in", &["auth", "login"], ""),
                sign_in("API billing (Console)", &["auth", "login", "--console"], ""),
                sign_in("Company SSO", &["auth", "login", "--sso"], ""),
            ],
            Setup::Codex => vec![
                sign_in("Sign in with ChatGPT", &["login"], ""),
                sign_in("With a device code", &["login", "--device-auth"], ""),
                sign_in(
                    "With an API key",
                    &[],
                    "Choose the API key option in Codex.",
                ),
            ],
            Setup::Antigravity => vec![
                sign_in("Sign in with Google", &["login"], ""),
                sign_in("Paste a code instead", &["login", "--no-browser"], ""),
            ],
            Setup::Gemini => vec![sign_in(
                "Start and sign in",
                &[],
                "Gemini asks how to sign in.",
            )],
            Setup::Copilot => vec![sign_in("Start and sign in", &[], "Type /login in Copilot.")],
            Setup::OpenCode => vec![sign_in(
                "Connect a provider",
                &[],
                "Type /connect in OpenCode.",
            )],
            Setup::Ollama => vec![sign_in(
                "Run Claude Code on it",
                &["launch", "claude"],
                "Pick a model; the first one is downloaded.",
            )],
        }
    }

    /// The program and arguments that run an install command in a console.
    pub fn installer(command: &str) -> (PathBuf, Vec<String>) {
        let (shell, args): (&str, &[&str]) = if cfg!(windows) {
            (
                "powershell",
                &["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command"],
            )
        } else {
            ("sh", &["-c"])
        };
        let program = which(shell, Path::new(".")).unwrap_or_else(|| PathBuf::from(shell));
        let mut args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        args.push(command.to_string());
        (program, args)
    }

    /// Where the program is, if it is installed.
    pub fn installed(self) -> Option<PathBuf> {
        which(self.program(), Path::new("."))
    }

    /// The command for one way of signing in.
    pub fn starter(self, how: &SignIn) -> Option<(PathBuf, Vec<String>)> {
        let path = self.installed()?;
        let script = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        let (program, mut args) = if cfg!(windows) && script {
            // npm installs a .cmd, which only cmd can run
            let shell = which("cmd", Path::new(".")).unwrap_or_else(|| "cmd".into());
            (shell, vec!["/c".into(), path.display().to_string()])
        } else {
            (path, Vec::new())
        };
        args.extend(how.args.iter().map(|a| a.to_string()));
        Some((program, args))
    }

    /// The email it is signed in with (only Claude Code and Codex say).
    pub fn login(self) -> Option<String> {
        match self {
            Setup::Claude => crate::accounts::claude_login(None),
            Setup::Codex => crate::accounts::codex_login(None),
            _ => None,
        }
    }

    /// Whether `login` can tell that nobody is signed in.
    pub fn knows_login(self) -> bool {
        matches!(self, Setup::Claude | Setup::Codex)
    }
}

/// The user's own folder, where the installers and the sign-in run.
pub fn home_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| ".".into())
}

/// Add to this process's PATH the folders Windows has on it now (an installer adds to the
/// saved PATH, which programs already running don't see) and `~/.local/bin`, where the
/// native installers put programs. Call before starting threads that read the environment.
pub fn refresh_path() {
    let now = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&now).collect();
    let mut added = saved_path();
    if let Some(local) = dirs::home_dir().map(|h| h.join(".local").join("bin")) {
        if local.is_dir() {
            added.push(local);
        }
    }
    let before = dirs.len();
    merge(&mut dirs, added);
    if dirs.len() != before {
        if let Ok(path) = std::env::join_paths(dirs) {
            std::env::set_var("PATH", path);
        }
    }
}

/// Append the folders not already there (compared as Windows does: case and a final
/// separator don't matter).
fn merge(dirs: &mut Vec<PathBuf>, more: Vec<PathBuf>) {
    let key = |p: &Path| {
        let s = p.to_string_lossy();
        let s = s.trim_end_matches(['\\', '/']);
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s.to_string()
        }
    };
    for d in more {
        if !d.as_os_str().is_empty() && !dirs.iter().any(|x| key(x) == key(&d)) {
            dirs.push(d);
        }
    }
}

/// The PATH saved in the registry: the PC's, then the user's.
#[cfg(windows)]
fn saved_path() -> Vec<PathBuf> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    [
        (
            HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
        ),
        (HKEY_CURRENT_USER, "Environment"),
    ]
    .into_iter()
    .filter_map(|(root, key)| registry_string(root, key, "Path"))
    .flat_map(|v| std::env::split_paths(&v).collect::<Vec<_>>())
    .collect()
}

#[cfg(not(windows))]
fn saved_path() -> Vec<PathBuf> {
    Vec::new()
}

/// A text value of the registry, with its %VARIABLES% filled in.
#[cfg(windows)]
fn registry_string(
    root: windows_sys::Win32::System::Registry::HKEY,
    key: &str,
    name: &str,
) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name) = (wide(key), wide(name));
    let mut buf = vec![0u16; 32 * 1024];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: the strings end in 0, and `bytes` is the size of `buf`
    let status = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            name.as_ptr(),
            // REG_EXPAND_SZ comes back expanded
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 {
        return None;
    }
    let len = (bytes as usize / 2).min(buf.len());
    Some(up_to_nul(&buf[..len]))
}

/// The text before the first 0. A saved PATH can have one in the middle (left by whatever
/// edited it); Windows stops there, and a variable can't be set to a text that holds one.
#[cfg(windows)]
fn up_to_nul(wide: &[u16]) -> String {
    let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_added_once() {
        let mut dirs = vec![PathBuf::from("/a/bin")];
        merge(
            &mut dirs,
            vec!["/a/bin/".into(), "".into(), "/b".into(), "/b".into()],
        );
        assert_eq!(dirs, vec![PathBuf::from("/a/bin"), PathBuf::from("/b")]);
    }

    #[test]
    fn every_agent_has_a_way_in() {
        for a in ALL {
            let methods = a.all_methods();
            assert!(!methods.is_empty(), "{a:?}");
            for m in methods {
                assert_eq!(Setup::installer(m.command).1.last().unwrap(), m.command);
                // a script is fetched over https
                assert!(m.needs.is_some() || m.command.contains("https://"));
            }
            assert!(!a.sign_ins().is_empty(), "{a:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn text_stops_at_the_first_nul() {
        let wide: Vec<u16> = "C:\\a;C:\\b\\\0junk\0".encode_utf16().collect();
        assert_eq!(up_to_nul(&wide), "C:\\a;C:\\b\\");
    }

    #[cfg(windows)]
    #[test]
    fn reads_the_saved_path() {
        // every Windows PC has System32 on the machine's PATH
        assert!(saved_path()
            .iter()
            .any(|p| p.to_string_lossy().to_lowercase().contains("system32")));
    }
}
