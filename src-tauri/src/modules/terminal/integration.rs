use base64::Engine;

use crate::contracts::{ShellPhase, TerminalStreamPayload};

const PREFIX: &[u8] = b"\x1b]633;";
const MAX_MARKER_BYTES: usize = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum ParsedTerminalItem {
    Output(String),
    Payload(TerminalStreamPayload),
}

pub struct IntegrationParser {
    nonce: String,
    buffer: Vec<u8>,
}

impl IntegrationParser {
    pub fn new(nonce: String) -> Self {
        Self {
            nonce,
            buffer: Vec::new(),
        }
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<ParsedTerminalItem> {
        self.buffer.extend_from_slice(bytes);
        self.drain(false)
    }

    pub fn finish(&mut self) -> Vec<ParsedTerminalItem> {
        self.drain(true)
    }

    fn drain(&mut self, finishing: bool) -> Vec<ParsedTerminalItem> {
        let mut items = Vec::new();
        loop {
            let Some(start) = find_subslice(&self.buffer, PREFIX) else {
                if finishing {
                    push_output(&mut items, std::mem::take(&mut self.buffer));
                } else {
                    let keep = partial_prefix_len(&self.buffer, PREFIX);
                    let candidate_len = self.buffer.len().saturating_sub(keep);
                    let flush_len = complete_utf8_prefix_len(&self.buffer[..candidate_len]);
                    if flush_len > 0 {
                        let output = self.buffer.drain(..flush_len).collect();
                        push_output(&mut items, output);
                    }
                }
                break;
            };

            if start > 0 {
                let output = self.buffer.drain(..start).collect();
                push_output(&mut items, output);
                continue;
            }

            let marker_start = PREFIX.len();
            let Some((terminator_index, terminator_len)) =
                find_terminator(&self.buffer[marker_start..])
            else {
                if self.buffer.len() > MAX_MARKER_BYTES || finishing {
                    let byte = self.buffer.remove(0);
                    push_output(&mut items, vec![byte]);
                    continue;
                }
                break;
            };
            let payload_end = marker_start + terminator_index;
            let payload = String::from_utf8_lossy(&self.buffer[marker_start..payload_end]);
            if let Some(parsed) = parse_marker(&payload, &self.nonce) {
                items.push(ParsedTerminalItem::Payload(parsed));
            }
            self.buffer.drain(..payload_end + terminator_len);
        }
        items
    }
}

fn push_output(items: &mut Vec<ParsedTerminalItem>, bytes: Vec<u8>) {
    if !bytes.is_empty() {
        items.push(ParsedTerminalItem::Output(
            String::from_utf8_lossy(&bytes).into_owned(),
        ));
    }
}

fn parse_marker(payload: &str, nonce: &str) -> Option<TerminalStreamPayload> {
    if payload.starts_with("W;") {
        return parse_wsl_directory_marker(payload, nonce);
    }
    if payload.starts_with("R;") {
        return parse_remote_directory_marker(payload, nonce);
    }
    let mut parts = payload.splitn(5, ';');
    let action = parts.next()?;
    if parts.next()? != nonce {
        return None;
    }
    match action {
        "A" => {
            let encoded_or_path = parts.next().unwrap_or_default();
            let cwd = decode_base64_string(encoded_or_path)
                .unwrap_or_else(|| encoded_or_path.trim_matches('"').to_string());
            Some(TerminalStreamPayload::ShellState {
                phase: ShellPhase::Prompt,
                command: None,
                cwd: (!cwd.is_empty()).then_some(cwd),
                exit_code: None,
            })
        }
        "B" => Some(TerminalStreamPayload::ShellState {
            phase: ShellPhase::CommandInput,
            command: None,
            cwd: None,
            exit_code: None,
        }),
        "D" => {
            let exit_code = parts.next().and_then(|value| value.parse::<i32>().ok());
            let command = parts.next().and_then(decode_base64_string);
            Some(TerminalStreamPayload::ShellState {
                phase: ShellPhase::Finished,
                command,
                cwd: None,
                exit_code,
            })
        }
        _ => None,
    }
}

fn parse_remote_directory_marker(payload: &str, nonce: &str) -> Option<TerminalStreamPayload> {
    let mut parts = payload.splitn(3, ';');
    if parts.next()? != "R" || parts.next()? != nonce {
        return None;
    }
    let cwd = parts.next()?;
    let valid = cwd.starts_with('/') && cwd.len() <= 4096 && !cwd.chars().any(char::is_control);
    valid.then(|| TerminalStreamPayload::ShellState {
        phase: ShellPhase::Prompt,
        command: None,
        cwd: Some(cwd.to_string()),
        exit_code: None,
    })
}

fn parse_wsl_directory_marker(payload: &str, nonce: &str) -> Option<TerminalStreamPayload> {
    let mut parts = payload.splitn(4, ';');
    if parts.next()? != "W" || parts.next()? != nonce {
        return None;
    }
    let distribution = parts.next()?;
    let linux_cwd = parts.next()?;
    let cwd = wsl_unc_path(distribution, linux_cwd)?;
    Some(TerminalStreamPayload::ShellState {
        phase: ShellPhase::Prompt,
        command: None,
        cwd: Some(cwd),
        exit_code: None,
    })
}

fn wsl_unc_path(distribution: &str, linux_cwd: &str) -> Option<String> {
    let distribution_valid = !distribution.is_empty()
        && distribution.len() <= 128
        && !distribution
            .chars()
            .any(|character| character.is_control() || matches!(character, '/' | '\\' | ';'));
    let cwd_valid = linux_cwd.starts_with('/')
        && linux_cwd.len() <= 4096
        && !linux_cwd
            .chars()
            .any(|character| character.is_control() || character == '\\');
    if !distribution_valid || !cwd_valid {
        return None;
    }
    Some(format!(
        r"\\wsl.localhost\{distribution}{}",
        linux_cwd.replace('/', r"\")
    ))
}

fn decode_base64_string(value: &str) -> Option<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value)
        .ok()?;
    String::from_utf8(bytes).ok()
}

fn find_terminator(bytes: &[u8]) -> Option<(usize, usize)> {
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == 0x07 {
            return Some((index, 1));
        }
        if *byte == 0x1b && bytes.get(index + 1) == Some(&b'\\') {
            return Some((index, 2));
        }
    }
    None
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn partial_prefix_len(bytes: &[u8], prefix: &[u8]) -> usize {
    let maximum = prefix.len().saturating_sub(1).min(bytes.len());
    (1..=maximum)
        .rev()
        .find(|length| bytes.ends_with(&prefix[..*length]))
        .unwrap_or(0)
}

fn complete_utf8_prefix_len(bytes: &[u8]) -> usize {
    match std::str::from_utf8(bytes) {
        Ok(_) => bytes.len(),
        Err(error) if error.error_len().is_none() => error.valid_up_to(),
        // PTY output can contain arbitrary bytes. Invalid complete sequences are
        // forwarded lossily so one bad byte cannot stall all later output.
        Err(_) => bytes.len(),
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine;

    use super::{IntegrationParser, ParsedTerminalItem};
    use crate::contracts::{ShellPhase, TerminalStreamPayload};

    #[test]
    fn parses_markers_split_between_chunks() {
        let nonce = "nonce-1";
        let path = base64::engine::general_purpose::STANDARD.encode("C:\\Users\\测试");
        let bytes = format!("before\x1b]633;A;{nonce};{path}\x07after");
        let mut parser = IntegrationParser::new(nonce.to_string());
        let mut items = parser.push(&bytes.as_bytes()[..12]);
        items.extend(parser.push(&bytes.as_bytes()[12..]));
        items.extend(parser.finish());

        assert_eq!(items[0], ParsedTerminalItem::Output("before".into()));
        assert!(matches!(
            &items[1],
            ParsedTerminalItem::Payload(TerminalStreamPayload::ShellState {
                phase: ShellPhase::Prompt,
                cwd: Some(cwd),
                ..
            }) if cwd == "C:\\Users\\测试"
        ));
        assert_eq!(items[2], ParsedTerminalItem::Output("after".into()));
    }

    #[test]
    fn parses_wsl_directory_as_scoped_unc_path() {
        let mut parser = IntegrationParser::new("trusted".into());
        let items = parser.push(b"\x1b]633;W;trusted;Ubuntu-24.04;/home/user/project;one\x07");
        assert!(matches!(
            &items[0],
            ParsedTerminalItem::Payload(TerminalStreamPayload::ShellState {
                phase: ShellPhase::Prompt,
                cwd: Some(cwd),
                ..
            }) if cwd == r"\\wsl.localhost\Ubuntu-24.04\home\user\project;one"
        ));
    }

    #[test]
    fn parses_remote_directory_and_preserves_semicolons() {
        let mut parser = IntegrationParser::new("trusted".into());
        let items = parser.push(b"\x1b]633;R;trusted;/home/user/project;one\x07");
        assert!(matches!(
            &items[0],
            ParsedTerminalItem::Payload(TerminalStreamPayload::ShellState {
                phase: ShellPhase::Prompt,
                cwd: Some(cwd),
                ..
            }) if cwd == "/home/user/project;one"
        ));
    }

    #[test]
    fn rejects_unsafe_remote_directory_markers() {
        let mut parser = IntegrationParser::new("trusted".into());
        let items = parser.push(
            b"before\x1b]633;R;trusted;relative/path\x07after\x1b]633;R;trusted;/home/user\nother\x07",
        );
        assert_eq!(
            items,
            vec![
                ParsedTerminalItem::Output("before".into()),
                ParsedTerminalItem::Output("after".into())
            ]
        );
    }

    #[test]
    fn rejects_unsafe_wsl_directory_markers() {
        let mut parser = IntegrationParser::new("trusted".into());
        let items = parser.push(
            b"before\x1b]633;W;trusted;Ubuntu/unsafe;/home/user\x07after\x1b]633;W;trusted;Ubuntu;relative/path\x07",
        );
        assert_eq!(
            items,
            vec![
                ParsedTerminalItem::Output("before".into()),
                ParsedTerminalItem::Output("after".into())
            ]
        );
    }

    #[test]
    fn ignores_spoofed_nonce() {
        let mut parser = IntegrationParser::new("trusted".into());
        let items = parser.push(b"\x1b]633;D;untrusted;0;Y21k\x07");
        assert!(items.is_empty());
    }

    #[test]
    fn cmd_finished_has_no_exit_code() {
        let mut parser = IntegrationParser::new("trusted".into());
        let items = parser.push(b"\x1b]633;D;trusted\x1b\\");
        assert!(matches!(
            &items[0],
            ParsedTerminalItem::Payload(TerminalStreamPayload::ShellState {
                phase: ShellPhase::Finished,
                exit_code: None,
                ..
            })
        ));
    }

    #[test]
    fn preserves_utf8_characters_split_between_output_chunks() {
        let mut parser = IntegrationParser::new("trusted".into());
        let bytes = "123456终端输出".as_bytes();
        let mut items = parser.push(&bytes[..8]);
        items.extend(parser.push(&bytes[8..11]));
        items.extend(parser.push(&bytes[11..]));
        items.extend(parser.finish());
        let output = items
            .into_iter()
            .filter_map(|item| match item {
                ParsedTerminalItem::Output(output) => Some(output),
                ParsedTerminalItem::Payload(_) => None,
            })
            .collect::<String>();
        assert_eq!(output, "123456终端输出");
    }

    #[test]
    fn forwards_plain_prompt_without_waiting_for_more_output() {
        let mut parser = IntegrationParser::new("trusted".into());
        let items = parser.push(br"PS C:\Users\Administrator> ");
        assert_eq!(
            items,
            vec![ParsedTerminalItem::Output(
                r"PS C:\Users\Administrator> ".into()
            )]
        );
    }
}
