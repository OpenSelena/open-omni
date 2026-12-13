
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CompletionTarget { Bash, Zsh, Fish, Powershell }
impl CompletionTarget { pub fn as_str(&self) -> &'static str { match self { Self::Bash=>"bash", Self::Zsh=>"zsh", Self::Fish=>"fish", Self::Powershell=>"powershell" } } }
pub const SUPPORTED_SHELLS: &[&str] = &["bash","zsh","fish","powershell"];
pub fn normalize_shell(v: &str) -> Option<CompletionTarget> {
    match v.trim().to_lowercase().as_str() { "bash"=>Some(CompletionTarget::Bash), "zsh"=>Some(CompletionTarget::Zsh), "fish"=>Some(CompletionTarget::Fish), "powershell"|"pwsh"=>Some(CompletionTarget::Powershell), _=>None }
}
pub fn is_supported_shell(v: &str) -> bool { normalize_shell(v).is_some() }
const OPTIONS: &str = "--help -h --version -v --best --mp3 --output -o --watch -w --theme --update --update-ytdlp --update-gallerydl -U --force --subs --embed-subs --thumb --embed-thumb --metadata --add-metadata --embed-chapters --audio-format --video-format --photos-only --videos-only --skip-existing --time --section --cookies --cookies-from-browser --proxy --geo-bypass --geo-country --limit-rate --sponsorblock --sponsorblock-remove --output-template --template --concurrency -c --completion";

pub fn generate_bash_completion() -> String {
    let dollar = "$";
    let cur = [dollar, "{COMP_WORDS[COMP_CWORD]}"].concat();
    let prev = [dollar, "{COMP_WORDS[COMP_CWORD-1]}"].concat();
    let mut s = String::new();
    s.push_str("# bash completion for open-omni\n_open_omni_completions() {\n    local cur prev\n    cur=\""); s.push_str(&cur); s.push_str("\"\n    prev=\""); s.push_str(&prev);
    s.push_str("\"\n    local options=\""); s.push_str(OPTIONS); s.push_str("\"\n");
    s.push_str(r#"    case "$prev" in
        --theme) COMPREPLY=($(compgen -W "auto light dark" -- "$cur")); return 0 ;;
        --audio-format) COMPREPLY=($(compgen -W "best aac flac mp3 m4a opus vorbis wav alac" -- "$cur")); return 0 ;;
        --video-format) COMPREPLY=($(compgen -W "mp4 mkv webm" -- "$cur")); return 0 ;;
        --completion) COMPREPLY=($(compgen -W "bash zsh fish powershell" -- "$cur")); return 0 ;;
        --cookies-from-browser) COMPREPLY=($(compgen -W "chrome firefox brave edge opera vivaldi safari chromium" -- "$cur")); return 0 ;;
        -o|--output) COMPREPLY=($(compgen -d -- "$cur")); return 0 ;;
        --cookies) COMPREPLY=($(compgen -f -- "$cur")); return 0 ;;
    esac
    if [[ "$cur" == -* ]]; then COMPREPLY=($(compgen -W "$options" -- "$cur")); return 0; fi
}
complete -F _open_omni_completions open-omni
complete -F _open_omni_completions openomni
complete -F _open_omni_completions omni
complete -F _open_omni_completions oo
"#);
    s
}

pub fn generate_zsh_completion() -> String {
    "#compdef open-omni\n_open_omni() {\n    _arguments -s -S \\\n        '(-h --help)'{-h,--help}'[Show help]' \\\n        '(-v --version)'{-v,--version}'[Show version]' \\\n        '--best[Download highest quality]' \\\n        '--mp3[Extract audio to MP3]' \\\n        '--audio-format[Audio format]:format:(best aac flac mp3 m4a opus vorbis wav alac)' \\\n        '--video-format[Video container]:format:(mp4 mkv webm)' \\\n        '--metadata[Embed metadata]' '--add-metadata[Embed metadata]' '--embed-chapters[Embed chapters]' \\\n        '(-o --output)'{-o,--output}'[Output directory]:dir:_files -/' \\\n        '(-w --watch)'{-w,--watch}'[Watch clipboard]' \\\n        '--theme[Theme]:theme:(auto light dark)' \\\n        '(-U --update)'{-U,--update}'[Update engines]' '--update-ytdlp[Update yt-dlp]' '--update-gallerydl[Update gallery-dl]' '--force[Force]' \\\n        '--subs[Subtitles]:langs:' '--embed-subs[Embed subtitles]' '--thumb[Thumbnail]' '--embed-thumb[Embed thumbnail]' \\\n        '--photos-only[Photos only]' '--videos-only[Videos only]' '--skip-existing[Skip existing]' \\\n        '--time[Time range]:range:' '--section[Time range]:range:' \\\n        '--cookies[Cookie file]:file:_files' '--cookies-from-browser[Browser]:browser:(chrome firefox brave edge opera vivaldi safari chromium)' \\\n        '--proxy[Proxy]:url:' '--geo-bypass[Geo bypass]' '--geo-country[Country]:code:' '--limit-rate[Rate]:rate:' \\\n        '--sponsorblock[SponsorBlock]' '--sponsorblock-remove[Categories]:cats:' \\\n        '(--output-template --template)'{--output-template,--template}'[Template]:template:' \\\n        '(-c --concurrency)'{-c,--concurrency}'[Concurrency]:n:' \\\n        '--completion[Shell]:shell:(bash zsh fish powershell)'\n}\ncompdef _open_omni open-omni openomni omni oo\n".to_string()
}

pub fn generate_fish_completion() -> String {
    let mut s = String::from("# fish completion for open-omni\ncomplete -c open-omni -f\n");
    let flags: &[&str] = &["help:h","version:v","best","mp3","watch:w","update:U","update-ytdlp","update-gallerydl","force","embed-subs","thumb","embed-thumb","metadata","add-metadata","embed-chapters","photos-only","videos-only","skip-existing","geo-bypass","sponsorblock"];
    for f in flags {
        if let Some((name, short)) = f.split_once(':') { s.push_str(&format!("complete -c open-omni -s {} -l {} -d \"{}\"\n", short, name, name)); }
        else { s.push_str(&format!("complete -c open-omni -l {} -d \"{}\"\n", f, f)); }
    }
    for (opt, vals) in [("theme","auto light dark"),("audio-format","best aac flac mp3 m4a opus vorbis wav alac"),("video-format","mp4 mkv webm"),("completion","bash zsh fish powershell"),("cookies-from-browser","chrome firefox brave edge opera vivaldi safari chromium")] {
        s.push_str(&format!("complete -c open-omni -l {} -x -a \"{}\"\n", opt, vals));
    }
    for opt in ["subs","audio-format","video-format","time","section","cookies","proxy","geo-country","limit-rate","sponsorblock-remove","output-template","template"] {
        s.push_str(&format!("complete -c open-omni -l {}\n", opt));
    }
    s.push_str("complete -c open-omni -s o -l output -r -a \"(__fish_complete_directories)\"\n");
    s.push_str("complete -c open-omni -s c -l concurrency\n");
    s.push_str("for cmd in openomni omni oo\n    complete -c $cmd -w open-omni\nend\n");
    s
}

pub fn generate_powershell_completion() -> String {
    "# PowerShell completion for open-omni\n$completer = {\n    param($wordToComplete, $commandAst, $cursorPosition)\n    $options = @('--help','-h','--version','-v','--best','--mp3','--output','-o','--watch','-w','--theme','--update','--update-ytdlp','--update-gallerydl','-U','--force','--subs','--embed-subs','--thumb','--embed-thumb','--metadata','--add-metadata','--embed-chapters','--audio-format','--video-format','--photos-only','--videos-only','--skip-existing','--time','--section','--cookies','--cookies-from-browser','--proxy','--geo-bypass','--geo-country','--limit-rate','--sponsorblock','--sponsorblock-remove','--output-template','--template','--concurrency','-c','--completion')\n    $options | Where-Object { $_ -like \"$wordToComplete*\" } | ForEach-Object { [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterName', $_) }\n}\nRegister-ArgumentCompleter -CommandName open-omni,openomni,omni,oo -ScriptBlock $completer\n".to_string()
}

pub fn generate_completion(target: CompletionTarget) -> String {
    match target { CompletionTarget::Bash => generate_bash_completion(), CompletionTarget::Zsh => generate_zsh_completion(), CompletionTarget::Fish => generate_fish_completion(), CompletionTarget::Powershell => generate_powershell_completion() }
}
