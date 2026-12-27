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
    fragments: Option<MarkerParts>,
}

impl IntegrationParser {
    pub fn new(nonce: String) -> Self {
        Self {
            nonce,
            buffer: Vec::new(),
            fragments: None,
        }
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<ParsedTerminalItem> {
        self.buffer.extend_from_slice(bytes);
        self.drain(false)
    }

    pub fn finish(&mut self) -> Vec<ParsedTerminalItem> {
        let items = self.drain(true);
        self.fragments = None;
        items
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
            if let Some(parsed) = parse_marker(&payload, &self.nonce, &mut self.fragments) {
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

struct MarkerParts {
    field: char,
    bytes: Vec<u8>,
}

impl MarkerParts {
    fn append(pending: Option<Self>, field: &str, offset: &str, data: &str) -> Option<Self> {
        let field = match field {
            "D" => 'D',
            "A" => 'A',
            _ => return None,
        };
        let offset = offset.parse::<usize>().ok()?;
        let mut value = if offset == 0 {
            Self {
                field,
                bytes: Vec::new(),
            }
        } else {
            pending.filter(|item| item.field == field && item.bytes.len() == offset)?
        };
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .ok()?;
        if bytes.is_empty() || bytes.len() > MAX_MARKER_BYTES.saturating_sub(offset) {
            return None;
        }
        value.bytes.extend_from_slice(&bytes);
        Some(value)
    }

    fn complete(self, field: char, bytes: &str) -> Option<String> {
        if self.field != field || self.bytes.len() != bytes.parse::<usize>().ok()? {
            return None;
        }
        String::from_utf8(self.bytes).ok()
    }
}

fn parse_marker(
    payload: &str,
    nonce: &str,
    pending: &mut Option<MarkerParts>,
) -> Option<TerminalStreamPayload> {
    let mut parts = payload.splitn(5, ';');
    let action = parts.next()?;
    if parts.next()? != nonce {
        return None;
    }
    let fragments = pending.take();
    match action {
        "W" => parse_wsl_directory_marker(payload, nonce),
        "R" => parse_remote_directory_marker(payload, nonce),
        "F" => {
            *pending = MarkerParts::append(fragments, parts.next()?, parts.next()?, parts.next()?);
            None
        }
        "A" => {
            let encoded_or_path = parts.next().unwrap_or_default();
            let cwd = if let Some(size) = encoded_or_path.strip_prefix('@') {
                fragments.and_then(|data| data.complete('A', size))
            } else {
                Some(
                    decode_base64_string(encoded_or_path)
                        .unwrap_or_else(|| encoded_or_path.trim_matches('"').to_string()),
                )
            };
            Some(TerminalStreamPayload::ShellState {
                phase: ShellPhase::Prompt,
                command: None,
                cwd: cwd.filter(|path| !path.is_empty()),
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
            let command = parts.next().and_then(|data| match data.strip_prefix('@') {
                Some(size) => fragments.and_then(|data| data.complete('D', size)),
                None => decode_base64_string(data),
            });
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

    fn fragment(field: char, offset: usize, bytes: &[u8]) -> String {
        let part = base64::engine::general_purpose::STANDARD.encode(bytes);
        format!("\x1b]633;F;trusted;{field};{offset};{part}\x07")
    }

    #[test]
    fn long_powershell_command_and_cwd_survive_utf8_and_stream_boundaries() {
        let command = format!("{}完成🌲", "x".repeat(119));
        let path = format!(r"Z:\{}\开发", "y".repeat(116));
        let mut wire = String::new();
        for (field, text) in [('D', &command), ('A', &path)] {
            for (index, part) in text.as_bytes().chunks(120).enumerate() {
                wire.push_str(&fragment(field, index * 120, part));
            }
            let exit = if field == 'D' { "-7;" } else { "" };
            wire.push_str(&format!(
                "\x1b]633;{field};trusted;{exit}@{}\x07",
                text.len()
            ));
        }
        for size in [1, 2, 7, 59, 128, wire.len()] {
            let mut parser = IntegrationParser::new("trusted".into());
            let mut items = Vec::new();
            for chunk in wire.as_bytes().chunks(size) {
                items.extend(parser.push(chunk));
            }
            items.extend(parser.finish());
            assert_eq!(
                items,
                vec![
                    ParsedTerminalItem::Payload(TerminalStreamPayload::ShellState {
                        phase: ShellPhase::Finished,
                        exit_code: Some(-7),
                        command: Some(command.clone()),
                        cwd: None,
                    }),
                    ParsedTerminalItem::Payload(TerminalStreamPayload::ShellState {
                        phase: ShellPhase::Prompt,
                        command: None,
                        cwd: Some(path.clone()),
                        exit_code: None,
                    }),
                ]
            );
        }
    }

    #[test]
    fn incomplete_mismatched_or_spoofed_fragments_cannot_enter_command_history() {
        let mut parser = IntegrationParser::new("trusted".into());
        for invalid in [
            fragment('D', 1, b"partial"),
            fragment('A', 0, b"abc"),
            fragment('D', 0, b"ab"),
            fragment('D', 0, b"abc").replace("trusted", "other"),
            fragment('D', 0, b"abc") + &fragment('D', 2, b"c"),
            fragment('D', 0, b"abc") + "\x1b]633;F;trusted;D;3;?\x07",
        ] {
            assert!(parser.push(invalid.as_bytes()).is_empty());
            for _ in 0..2 {
                let state = parser.push(b"\x1b]633;D;trusted;12;@3\x07");
                assert!(matches!(
                    &state[..],
                    [ParsedTerminalItem::Payload(
                        TerminalStreamPayload::ShellState {
                            phase: ShellPhase::Finished,
                            exit_code: Some(12),
                            command: None,
                            ..
                        }
                    )]
                ));
            }
        }
    }

    #[test]
    fn fragments_are_bounded_and_cleared_by_mismatched_length_or_eof() {
        let mut parser = IntegrationParser::new("trusted".into());
        let bytes = vec![b'x'; super::MAX_MARKER_BYTES];
        for (index, part) in bytes.chunks(120).enumerate() {
            assert!(
                parser
                    .push(fragment('D', index * 120, part).as_bytes())
                    .is_empty()
            );
        }
        assert_eq!(parser.fragments.as_ref().unwrap().bytes.len(), bytes.len());
        assert!(
            parser
                .push(fragment('D', bytes.len(), b"z").as_bytes())
                .is_empty()
        );
        assert!(parser.fragments.is_none());
        assert!(parser.push(fragment('D', 0, b"new").as_bytes()).is_empty());
        assert!(parser.finish().is_empty());
        assert!(parser.fragments.is_none());
    }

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
