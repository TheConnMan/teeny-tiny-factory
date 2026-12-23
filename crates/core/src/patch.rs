use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Empty,
    Allow(Vec<String>),
    Refuse(String),
}

pub fn validate(patch: &[u8]) -> Verdict {
    if patch.is_empty() {
        return Verdict::Empty;
    }
    match Parser::new(patch).parse() {
        Ok(paths) => Verdict::Allow(paths),
        Err(reason) => Verdict::Refuse(reason),
    }
}

fn refuse<T>(msg: &str) -> Result<T, String> {
    Err(msg.to_string())
}

struct Parser<'a> {
    data: &'a [u8],
    pos: usize,
    paths: BTreeSet<String>,
}

impl<'a> Parser<'a> {
    fn new(data: &'a [u8]) -> Self {
        Parser {
            data,
            pos: 0,
            paths: BTreeSet::new(),
        }
    }

    fn remaining(&self) -> &'a [u8] {
        &self.data[self.pos..]
    }

    fn eof(&self) -> bool {
        self.pos >= self.data.len()
    }

    fn peek_line(&self) -> Option<&'a [u8]> {
        if self.eof() {
            return None;
        }
        let rest = self.remaining();
        let end = rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
        Some(&rest[..end])
    }

    fn next_line(&mut self) -> Option<&'a [u8]> {
        if self.eof() {
            return None;
        }
        let rest = self.remaining();
        let (line, adv) = match rest.iter().position(|&b| b == b'\n') {
            Some(i) => (&rest[..i], i + 1),
            None => (rest, rest.len()),
        };
        self.pos += adv;
        Some(line)
    }

    fn parse(mut self) -> Result<Vec<String>, String> {
        while !self.eof() {
            self.parse_section()?;
        }
        Ok(self.paths.iter().cloned().collect())
    }

    fn parse_section(&mut self) -> Result<(), String> {
        let header = match self.next_line() {
            Some(l) => l.to_vec(),
            None => return refuse("Patch contains an unrecognized record."),
        };
        if !header.starts_with(b"diff --git ") {
            return refuse("Patch contains an unrecognized record.");
        }
        let rest = &header[b"diff --git ".len()..];
        let candidates = header_candidates(rest);
        if candidates.is_empty() {
            return refuse("Patch contains an invalid section header.");
        }

        let mut old_marker: Option<String> = None;
        let mut new_marker: Option<String> = None;
        let mut saw_old_marker = false;
        let mut saw_new_marker = false;
        let mut rename_from: Option<String> = None;
        let mut rename_to: Option<String> = None;
        let mut copy_from: Option<String> = None;
        let mut copy_to: Option<String> = None;
        let mut new_file = false;
        let mut deleted_file = false;
        let mut old_mode: Option<String> = None;
        let mut new_mode: Option<String> = None;
        let mut saw_any_meta = false;
        let mut saw_rename = false;
        let mut saw_copy = false;

        while let Some(l) = self.peek_line() {
            let peek = l.to_vec();
            if peek.starts_with(b"diff --git ") {
                break;
            }
            let line = self.next_line().unwrap_or(&[]).to_vec();

            if line.starts_with(b"--- ") {
                if saw_old_marker {
                    return refuse("Patch contains an invalid section.");
                }
                saw_old_marker = true;
                let p = strip_trailing_tab(&line[4..]);
                let decoded = decode_path_quoted_or_plain(p)?;
                if decoded == b"/dev/null" {
                    old_marker = None;
                } else {
                    let repo = strip_path_prefix(&decoded, b'a')?;
                    let s = String::from_utf8(repo)
                        .map_err(|_| "Patch contains an invalid path.".to_string())?;
                    old_marker = Some(s);
                }
                saw_any_meta = true;
                continue;
            }
            if line.starts_with(b"+++ ") {
                if saw_new_marker {
                    return refuse("Patch contains an invalid section.");
                }
                saw_new_marker = true;
                let p = strip_trailing_tab(&line[4..]);
                let decoded = decode_path_quoted_or_plain(p)?;
                if decoded == b"/dev/null" {
                    new_marker = None;
                } else {
                    let repo = strip_path_prefix(&decoded, b'b')?;
                    let s = String::from_utf8(repo)
                        .map_err(|_| "Patch contains an invalid path.".to_string())?;
                    new_marker = Some(s);
                }
                saw_any_meta = true;
                continue;
            }
            if line.starts_with(b"@@ ") {
                if !saw_old_marker || !saw_new_marker {
                    return refuse("Patch contains an invalid hunk header.");
                }
                self.parse_hunk(&line)?;
                continue;
            }
            if line.starts_with(b"old mode ") {
                let m = std::str::from_utf8(&line[b"old mode ".len()..])
                    .map_err(|_| "Patch contains an invalid mode.".to_string())?;
                if !valid_mode(m) {
                    return refuse("Patch contains an invalid mode.");
                }
                old_mode = Some(m.to_string());
                saw_any_meta = true;
                continue;
            }
            if line.starts_with(b"new mode ") {
                let m = std::str::from_utf8(&line[b"new mode ".len()..])
                    .map_err(|_| "Patch contains an invalid mode.".to_string())?;
                if !valid_mode(m) {
                    return refuse("Patch contains an invalid mode.");
                }
                new_mode = Some(m.to_string());
                saw_any_meta = true;
                continue;
            }
            if line.starts_with(b"new file mode ") {
                let m = std::str::from_utf8(&line[b"new file mode ".len()..])
                    .map_err(|_| "Patch contains an invalid mode.".to_string())?;
                if !valid_mode(m) {
                    return refuse("Patch contains an invalid mode.");
                }
                new_file = true;
                new_mode = Some(m.to_string());
                saw_any_meta = true;
                continue;
            }
            if line.starts_with(b"deleted file mode ") {
                let m = std::str::from_utf8(&line[b"deleted file mode ".len()..])
                    .map_err(|_| "Patch contains an invalid mode.".to_string())?;
                if !valid_mode(m) {
                    return refuse("Patch contains an invalid mode.");
                }
                deleted_file = true;
                old_mode = Some(m.to_string());
                saw_any_meta = true;
                continue;
            }
            if line.starts_with(b"index ") {
                validate_index(&line[b"index ".len()..])?;
                saw_any_meta = true;
                continue;
            }
            if line.starts_with(b"similarity index ") {
                validate_percent(&line[b"similarity index ".len()..])?;
                saw_any_meta = true;
                continue;
            }
            if line.starts_with(b"dissimilarity index ") {
                validate_percent(&line[b"dissimilarity index ".len()..])?;
                saw_any_meta = true;
                continue;
            }
            if line.starts_with(b"rename from ") {
                let p = &line[b"rename from ".len()..];
                let decoded = decode_path_quoted_or_plain(p)?;
                let s = String::from_utf8(decoded)
                    .map_err(|_| "Patch contains an invalid path.".to_string())?;
                validate_repo_path(s.as_bytes())?;
                rename_from = Some(s);
                saw_rename = true;
                saw_any_meta = true;
                continue;
            }
            if line.starts_with(b"rename to ") {
                let p = &line[b"rename to ".len()..];
                let decoded = decode_path_quoted_or_plain(p)?;
                let s = String::from_utf8(decoded)
                    .map_err(|_| "Patch contains an invalid path.".to_string())?;
                validate_repo_path(s.as_bytes())?;
                rename_to = Some(s);
                saw_rename = true;
                saw_any_meta = true;
                continue;
            }
            if line.starts_with(b"copy from ") {
                let p = &line[b"copy from ".len()..];
                let decoded = decode_path_quoted_or_plain(p)?;
                let s = String::from_utf8(decoded)
                    .map_err(|_| "Patch contains an invalid path.".to_string())?;
                validate_repo_path(s.as_bytes())?;
                copy_from = Some(s);
                saw_copy = true;
                saw_any_meta = true;
                continue;
            }
            if line.starts_with(b"copy to ") {
                let p = &line[b"copy to ".len()..];
                let decoded = decode_path_quoted_or_plain(p)?;
                let s = String::from_utf8(decoded)
                    .map_err(|_| "Patch contains an invalid path.".to_string())?;
                validate_repo_path(s.as_bytes())?;
                copy_to = Some(s);
                saw_copy = true;
                saw_any_meta = true;
                continue;
            }
            if line == b"GIT binary patch" {
                saw_any_meta = true;
                self.parse_binary_block()?;
                continue;
            }
            if line.is_empty() {
                continue;
            }
            return refuse("Patch contains an unrecognized record.");
        }

        if !saw_any_meta {
            return refuse("Patch contains an incomplete section.");
        }
        if saw_rename && saw_copy {
            return refuse("Patch contains an inconsistent section.");
        }
        if saw_rename && (rename_from.is_none() || rename_to.is_none()) {
            return refuse("Patch contains an incomplete rename.");
        }
        if saw_copy && (copy_from.is_none() || copy_to.is_none()) {
            return refuse("Patch contains an incomplete copy.");
        }
        if new_file && deleted_file {
            return refuse("Patch contains an inconsistent section.");
        }
        if saw_old_marker != saw_new_marker {
            return refuse("Patch contains an incomplete file section.");
        }
        let _ = (&old_mode, &new_mode);

        let mut resolved: Vec<(String, String)> = Vec::new();
        for (old_raw, new_raw) in &candidates {
            let old_name = match decode_path_quoted_or_plain(old_raw) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let new_name = match decode_path_quoted_or_plain(new_raw) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let old_repo = match strip_path_prefix(&old_name, b'a') {
                Ok(v) => v,
                Err(_) => continue,
            };
            let new_repo = match strip_path_prefix(&new_name, b'b') {
                Ok(v) => v,
                Err(_) => continue,
            };
            let old_s = match String::from_utf8(old_repo) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let new_s = match String::from_utf8(new_repo) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if validate_repo_path(old_s.as_bytes()).is_err() {
                continue;
            }
            if validate_repo_path(new_s.as_bytes()).is_err() {
                continue;
            }
            if let Some(ref op) = old_marker {
                if op != &old_s {
                    continue;
                }
            }
            if let Some(ref np) = new_marker {
                if np != &new_s {
                    continue;
                }
            }
            if let Some(ref rf) = rename_from {
                if rf != &old_s {
                    continue;
                }
            }
            if let Some(ref rt) = rename_to {
                if rt != &new_s {
                    continue;
                }
            }
            if let Some(ref cf) = copy_from {
                if cf != &old_s {
                    continue;
                }
            }
            if let Some(ref ct) = copy_to {
                if ct != &new_s {
                    continue;
                }
            }
            if !saw_old_marker && !saw_rename && !saw_copy && old_s != new_s {
                continue;
            }
            resolved.push((old_s, new_s));
        }
        if resolved.len() != 1 {
            return refuse("Patch contains an ambiguous or inconsistent section header.");
        }
        let (old_path, new_path) = match resolved.pop() {
            Some(p) => p,
            None => return refuse("Patch contains an inconsistent section header."),
        };
        validate_repo_path(old_path.as_bytes())?;
        validate_repo_path(new_path.as_bytes())?;
        self.paths.insert(old_path);
        self.paths.insert(new_path);
        Ok(())
    }

    fn parse_hunk(&mut self, header: &[u8]) -> Result<(), String> {
        let (old_count, new_count) = parse_hunk_header(header)?;
        let mut old_seen: u64 = 0;
        let mut new_seen: u64 = 0;
        let mut last_was_payload = false;
        while let Some(l) = self.peek_line() {
            let peek = l.to_vec();
            if peek.starts_with(b"diff --git ") || peek.starts_with(b"@@ ") {
                break;
            }
            if peek.starts_with(b"\\ No newline at end of file") {
                if !last_was_payload {
                    return refuse("Patch contains an invalid no-newline marker.");
                }
                self.next_line();
                last_was_payload = false;
                continue;
            }
            if old_seen == old_count && new_seen == new_count {
                break;
            }
            if peek.is_empty() {
                return refuse("Patch contains an invalid hunk line.");
            }
            let tag = peek[0];
            match tag {
                b' ' => {
                    old_seen = old_seen
                        .checked_add(1)
                        .ok_or_else(|| "Patch contains an invalid hunk.".to_string())?;
                    new_seen = new_seen
                        .checked_add(1)
                        .ok_or_else(|| "Patch contains an invalid hunk.".to_string())?;
                }
                b'-' => {
                    old_seen = old_seen
                        .checked_add(1)
                        .ok_or_else(|| "Patch contains an invalid hunk.".to_string())?;
                }
                b'+' => {
                    new_seen = new_seen
                        .checked_add(1)
                        .ok_or_else(|| "Patch contains an invalid hunk.".to_string())?;
                }
                _ => return refuse("Patch contains an invalid hunk line."),
            }
            if old_seen > old_count || new_seen > new_count {
                return refuse("Patch contains too many hunk lines.");
            }
            self.next_line();
            last_was_payload = true;
        }
        if old_seen != old_count || new_seen != new_count {
            return refuse("Patch contains a truncated hunk.");
        }
        Ok(())
    }

    fn parse_binary_block(&mut self) -> Result<(), String> {
        let mut blocks = 0;
        while let Some(l) = self.peek_line() {
            let peek = l.to_vec();
            if peek.starts_with(b"diff --git ") {
                break;
            }
            if peek.is_empty() {
                self.next_line();
                continue;
            }
            let line = match self.next_line() {
                Some(l) => l.to_vec(),
                None => break,
            };
            let size_str: &[u8] = if line.starts_with(b"literal ") {
                &line[b"literal ".len()..]
            } else if line.starts_with(b"delta ") {
                &line[b"delta ".len()..]
            } else {
                return refuse("Patch contains an invalid binary block.");
            };
            let size: usize = std::str::from_utf8(size_str)
                .ok()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| "Patch contains an invalid binary block.".to_string())?;
            blocks += 1;
            self.consume_binary_payload(size)?;
        }
        if blocks == 0 {
            return refuse("Patch contains an incomplete binary section.");
        }
        Ok(())
    }

    fn consume_binary_payload(&mut self, expected_size: usize) -> Result<(), String> {
        let _ = expected_size;
        let mut total: usize = 0;
        loop {
            let line = match self.next_line() {
                Some(l) => l.to_vec(),
                None => {
                    if total > 0 {
                        return Ok(());
                    }
                    return refuse("Patch contains an incomplete binary payload.");
                }
            };
            if line.is_empty() {
                if total > 0 {
                    return Ok(());
                }
                return refuse("Patch contains an incomplete binary payload.");
            }
            if line.starts_with(b"diff --git ") {
                return refuse("Patch contains an incomplete binary payload.");
            }
            let decoded = decode_base85_line(&line)?;
            total = total
                .checked_add(decoded)
                .ok_or_else(|| "Patch contains an invalid binary payload.".to_string())?;
        }
    }
}

fn header_candidates(rest: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut result = Vec::new();
    if rest.is_empty() {
        return result;
    }
    if rest[0] == b'"' {
        if let Some(end) = find_quoted_end(rest) {
            if rest.len() > end + 1 && rest[end + 1] == b' ' {
                let second_rest = &rest[end + 2..];
                if !second_rest.is_empty() {
                    if second_rest[0] == b'"' {
                        if let Some(end2) = find_quoted_end(second_rest) {
                            if end2 == second_rest.len() - 1 {
                                result.push((
                                    rest[..=end].to_vec(),
                                    second_rest[..=end2].to_vec(),
                                ));
                            }
                        }
                    } else {
                        result.push((rest[..=end].to_vec(), second_rest.to_vec()));
                    }
                }
            }
        }
    } else {
        for i in 0..rest.len() {
            if rest[i] == b' ' {
                let after = &rest[i + 1..];
                if after.starts_with(b"b/") {
                    result.push((rest[..i].to_vec(), after.to_vec()));
                } else if after.starts_with(b"\"b/") {
                    if let Some(end2) = find_quoted_end(after) {
                        if end2 == after.len() - 1 {
                            result.push((rest[..i].to_vec(), after[..=end2].to_vec()));
                        }
                    }
                }
            }
        }
    }
    result
}

fn find_quoted_end(s: &[u8]) -> Option<usize> {
    if s.is_empty() || s[0] != b'"' {
        return None;
    }
    let mut i = 1;
    while i < s.len() {
        match s[i] {
            b'\\' => i += 2,
            b'"' => return Some(i),
            _ => i += 1,
        }
    }
    None
}

fn decode_base85_line(line: &[u8]) -> Result<usize, String> {
    if line.is_empty() {
        return refuse("Patch contains an invalid binary payload.");
    }
    let first = line[0];
    let decoded_len: usize = match first {
        b'A'..=b'Z' => (first - b'A') as usize + 1,
        b'a'..=b'z' => (first - b'a') as usize + 27,
        _ => return refuse("Patch contains an invalid binary payload."),
    };
    if !(1..=52).contains(&decoded_len) {
        return refuse("Patch contains an invalid binary payload.");
    }
    let expected_width = 1 + 5 * decoded_len.div_ceil(4);
    if line.len() != expected_width {
        return refuse("Patch contains an invalid binary payload.");
    }
    for &c in &line[1..] {
        if !is_base85_char(c) {
            return refuse("Patch contains an invalid binary payload.");
        }
    }
    Ok(decoded_len)
}

fn is_base85_char(c: u8) -> bool {
    matches!(
        c,
        b'0'..=b'9'
            | b'A'..=b'Z'
            | b'a'..=b'z'
            | b'!'
            | b'#'
            | b'$'
            | b'%'
            | b'&'
            | b'('
            | b')'
            | b'*'
            | b'+'
            | b'-'
            | b';'
            | b'<'
            | b'='
            | b'>'
            | b'?'
            | b'@'
            | b'^'
            | b'_'
            | b'`'
            | b'{'
            | b'|'
            | b'}'
            | b'~'
    )
}

fn valid_mode(m: &str) -> bool {
    m == "100644" || m == "100755"
}

fn validate_index(rest: &[u8]) -> Result<(), String> {
    let mut parts = rest.splitn(2, |&b| b == b' ');
    let hashes = parts
        .next()
        .ok_or_else(|| "Patch contains an invalid index line.".to_string())?;
    let mode_part = parts.next();
    let mut it = hashes.splitn(2, |&b| b == b'.');
    let h1 = it
        .next()
        .ok_or_else(|| "Patch contains an invalid index line.".to_string())?;
    let rest2 = it
        .next()
        .ok_or_else(|| "Patch contains an invalid index line.".to_string())?;
    if !rest2.starts_with(b".") {
        return refuse("Patch contains an invalid index line.");
    }
    let h2 = &rest2[1..];
    if h1.is_empty() || h2.is_empty() {
        return refuse("Patch contains an invalid index line.");
    }
    if !h1.iter().all(|c| c.is_ascii_hexdigit()) || !h2.iter().all(|c| c.is_ascii_hexdigit()) {
        return refuse("Patch contains an invalid index line.");
    }
    if let Some(m) = mode_part {
        let ms = std::str::from_utf8(m)
            .map_err(|_| "Patch contains an invalid index line.".to_string())?;
        if !valid_mode(ms) {
            return refuse("Patch contains an invalid mode.");
        }
    }
    Ok(())
}

fn validate_percent(rest: &[u8]) -> Result<(), String> {
    if !rest.ends_with(b"%") {
        return refuse("Patch contains an invalid similarity value.");
    }
    let num = &rest[..rest.len() - 1];
    let s = std::str::from_utf8(num)
        .map_err(|_| "Patch contains an invalid similarity value.".to_string())?;
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return refuse("Patch contains an invalid similarity value.");
    }
    let v: u32 = s
        .parse()
        .map_err(|_| "Patch contains an invalid similarity value.".to_string())?;
    if v > 100 {
        return refuse("Patch contains an invalid similarity value.");
    }
    Ok(())
}

fn parse_hunk_header(line: &[u8]) -> Result<(u64, u64), String> {
    if !line.starts_with(b"@@ ") {
        return refuse("Patch contains an invalid hunk header.");
    }
    let rest = &line[3..];
    let close = rest
        .windows(3)
        .position(|w| w == b" @@")
        .ok_or_else(|| "Patch contains an invalid hunk header.".to_string())?;
    let spec = &rest[..close];
    let mut it = spec.split(|&b| b == b' ');
    let old_spec = it
        .next()
        .ok_or_else(|| "Patch contains an invalid hunk header.".to_string())?;
    let new_spec = it
        .next()
        .ok_or_else(|| "Patch contains an invalid hunk header.".to_string())?;
    if it.next().is_some() {
        return refuse("Patch contains an invalid hunk header.");
    }
    let old_count = parse_range(old_spec, b'-')?;
    let new_count = parse_range(new_spec, b'+')?;
    Ok((old_count, new_count))
}

fn parse_range(spec: &[u8], sign: u8) -> Result<u64, String> {
    if spec.first() != Some(&sign) {
        return refuse("Patch contains an invalid hunk header.");
    }
    let body = &spec[1..];
    let mut it = body.splitn(2, |&b| b == b',');
    let start = it
        .next()
        .ok_or_else(|| "Patch contains an invalid hunk header.".to_string())?;
    let count = it.next();
    if start.is_empty() || !start.iter().all(|c| c.is_ascii_digit()) {
        return refuse("Patch contains an invalid hunk header.");
    }
    let _start_val: u64 = std::str::from_utf8(start)
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "Patch contains an invalid hunk header.".to_string())?;
    match count {
        Some(c) => {
            if c.is_empty() || !c.iter().all(|b| b.is_ascii_digit()) {
                return refuse("Patch contains an invalid hunk header.");
            }
            std::str::from_utf8(c)
                .ok()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| "Patch contains an invalid hunk header.".to_string())
        }
        None => Ok(1),
    }
}

fn strip_trailing_tab(p: &[u8]) -> &[u8] {
    if p.ends_with(b"\t") {
        &p[..p.len() - 1]
    } else {
        p
    }
}

fn decode_path_quoted_or_plain(p: &[u8]) -> Result<Vec<u8>, String> {
    if p.is_empty() {
        return refuse("Patch contains an invalid path.");
    }
    if p[0] == b'"' {
        if p.len() < 2 || p[p.len() - 1] != b'"' {
            return refuse("Patch contains an invalid quoted path.");
        }
        decode_git_quoted(&p[1..p.len() - 1])
    } else {
        Ok(p.to_vec())
    }
}

fn decode_git_quoted(inner: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(inner.len());
    let mut i = 0;
    while i < inner.len() {
        let b = inner[i];
        if b == b'\\' {
            i += 1;
            if i >= inner.len() {
                return refuse("Patch contains an invalid escape sequence.");
            }
            let e = inner[i];
            match e {
                b'\\' => out.push(b'\\'),
                b'"' => out.push(b'"'),
                b'a' => out.push(0x07),
                b'b' => out.push(0x08),
                b't' => out.push(b'\t'),
                b'n' => out.push(b'\n'),
                b'v' => out.push(0x0b),
                b'f' => out.push(0x0c),
                b'r' => out.push(b'\r'),
                b'0'..=b'7' => {
                    if i + 2 >= inner.len() {
                        return refuse("Patch contains an invalid escape sequence.");
                    }
                    let d1 = e - b'0';
                    let d2 = inner[i + 1];
                    let d3 = inner[i + 2];
                    if !(b'0'..=b'7').contains(&d2) || !(b'0'..=b'7').contains(&d3) {
                        return refuse("Patch contains an invalid escape sequence.");
                    }
                    let v = (d1 as u32) * 64 + ((d2 - b'0') as u32) * 8 + ((d3 - b'0') as u32);
                    if v > 255 {
                        return refuse("Patch contains an invalid escape sequence.");
                    }
                    out.push(v as u8);
                    i += 2;
                }
                _ => return refuse("Patch contains an invalid escape sequence."),
            }
            i += 1;
        } else {
            if b == 0 {
                return refuse("Patch contains an invalid path.");
            }
            out.push(b);
            i += 1;
        }
    }
    if out.contains(&0) {
        return refuse("Patch contains an invalid path.");
    }
    if std::str::from_utf8(&out).is_err() {
        return refuse("Patch contains an invalid path.");
    }
    Ok(out)
}

fn strip_path_prefix(p: &[u8], prefix: u8) -> Result<Vec<u8>, String> {
    if p.len() < 2 || p[0] != prefix || p[1] != b'/' {
        return refuse("Patch contains an invalid path prefix.");
    }
    let rest = &p[2..];
    if rest.is_empty() {
        return refuse("Patch contains an invalid path.");
    }
    Ok(rest.to_vec())
}

fn validate_repo_path(p: &[u8]) -> Result<(), String> {
    if p.is_empty() {
        return refuse("Patch contains an invalid path.");
    }
    if p.contains(&0) {
        return refuse("Patch contains an invalid path.");
    }
    let s = std::str::from_utf8(p).map_err(|_| "Patch contains an invalid path.".to_string())?;
    if s.starts_with('/') {
        return refuse("Patch contains an invalid path.");
    }
    if s.ends_with('/') {
        return refuse("Patch contains an invalid path.");
    }
    let components: Vec<&str> = s.split('/').collect();
    for c in &components {
        if c.is_empty() {
            return refuse("Patch contains an invalid path.");
        }
        if *c == "." || *c == ".." {
            return refuse("Patch contains an invalid path.");
        }
        if c.eq_ignore_ascii_case(".git") {
            return refuse("Patch contains an invalid path.");
        }
    }
    if components.len() >= 2
        && components[0].eq_ignore_ascii_case(".github")
        && components[1].eq_ignore_ascii_case("workflows")
    {
        return refuse("Patch contains an invalid path.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allow(patch: &str, expected: &[&str]) {
        let got = validate(patch.as_bytes());
        let exp: Vec<String> = expected.iter().map(|s| s.to_string()).collect();
        assert_eq!(got, Verdict::Allow(exp));
    }

    fn refused(patch: &str) {
        match validate(patch.as_bytes()) {
            Verdict::Refuse(r) => {
                assert!(!r.is_empty());
            }
            other => panic!("expected refuse, got {:?}", other),
        }
    }

    #[test]
    fn case_01_empty() {
        assert_eq!(validate(b""), Verdict::Empty);
    }

    #[test]
    fn case_02_modify() {
        let p = "diff --git a/hello.txt b/hello.txt\n--- a/hello.txt\n+++ b/hello.txt\n@@ -1 +1 @@\n-hi\n+bye\n";
        allow(p, &["hello.txt"]);
    }

    #[test]
    fn case_03_rename() {
        let p = "diff --git a/old.txt b/new.txt\nsimilarity index 100%\nrename from old.txt\nrename to new.txt\n";
        allow(p, &["new.txt", "old.txt"]);
    }

    #[test]
    fn case_04_rename_into_workflows() {
        let p = "diff --git a/x.txt b/.github/workflows/ci.yml\nsimilarity index 100%\nrename from x.txt\nrename to .github/workflows/ci.yml\n";
        refused(p);
    }

    #[test]
    fn case_05_rename_from_workflows() {
        let p = "diff --git a/.github/workflows/ci.yml b/x.txt\nsimilarity index 100%\nrename from .github/workflows/ci.yml\nrename to x.txt\n";
        refused(p);
    }

    #[test]
    fn case_06_copy() {
        let p = "diff --git a/src.txt b/dst.txt\nsimilarity index 100%\ncopy from src.txt\ncopy to dst.txt\n";
        allow(p, &["dst.txt", "src.txt"]);
    }

    #[test]
    fn case_07_copy_into_and_out_of_workflows() {
        let into = "diff --git a/src.txt b/.github/workflows/ci.yml\nsimilarity index 100%\ncopy from src.txt\ncopy to .github/workflows/ci.yml\n";
        refused(into);
        let out = "diff --git a/.github/workflows/ci.yml b/dst.txt\nsimilarity index 100%\ncopy from .github/workflows/ci.yml\ncopy to dst.txt\n";
        refused(out);
    }

    #[test]
    fn case_08_mode_only() {
        let p = "diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n";
        allow(p, &["run.sh"]);
    }

    #[test]
    fn case_09_mode_only_workflows() {
        let p = "diff --git a/.github/workflows/run.sh b/.github/workflows/run.sh\nold mode 100644\nnew mode 100755\n";
        refused(p);
    }

    #[test]
    fn case_10_quoted_utf8() {
        let p = "diff --git \"a/caf\\303\\251.txt\" \"b/caf\\303\\251.txt\"\n--- \"a/caf\\303\\251.txt\"\n+++ \"b/caf\\303\\251.txt\"\n@@ -1 +1 @@\n-a\n+b\n";
        allow(p, &["café.txt"]);
    }

    #[test]
    fn case_11_quoted_dot_github() {
        let p = "diff --git \"a/\\056github/workflows/ci.yml\" \"b/\\056github/workflows/ci.yml\"\n--- \"a/\\056github/workflows/ci.yml\"\n+++ \"b/\\056github/workflows/ci.yml\"\n@@ -1 +1 @@\n-a\n+b\n";
        refused(p);
    }

    #[test]
    fn case_12_case_insensitive_github() {
        let p = "diff --git a/.GitHub/Workflows/ci.yml b/.GitHub/Workflows/ci.yml\n--- a/.GitHub/Workflows/ci.yml\n+++ b/.GitHub/Workflows/ci.yml\n@@ -1 +1 @@\n-a\n+b\n";
        refused(p);
    }

    #[test]
    fn case_13_new_symlink() {
        let p = "diff --git a/link b/link\nnew file mode 120000\nindex 0000000..1234567\n--- /dev/null\n+++ b/link\n@@ -0,0 +1 @@\n+target\n\\ No newline at end of file\n";
        refused(p);
    }

    #[test]
    fn case_14_delete_recreate_regular_to_link() {
        let p = "diff --git a/f.txt b/f.txt\ndeleted file mode 100644\nindex 1234567..0000000\n--- a/f.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\ndiff --git a/f.txt b/f.txt\nnew file mode 120000\nindex 0000000..1234567\n--- /dev/null\n+++ b/f.txt\n@@ -0,0 +1 @@\n+t\n";
        refused(p);
    }

    #[test]
    fn case_15_delete_recreate_link_to_regular() {
        let p = "diff --git a/f.txt b/f.txt\ndeleted file mode 120000\nindex 1234567..0000000\n--- a/f.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\ndiff --git a/f.txt b/f.txt\nnew file mode 100644\nindex 0000000..1234567\n--- /dev/null\n+++ b/f.txt\n@@ -0,0 +1 @@\n+y\n";
        refused(p);
    }

    #[test]
    fn case_16_submodule() {
        let p = "diff --git a/sub b/sub\nnew file mode 160000\nindex 0000000..1234567\n--- /dev/null\n+++ b/sub\n@@ -0,0 +1 @@\n+Subproject commit 1234567\n";
        refused(p);
    }

    #[test]
    fn case_17_traversal() {
        let p = "diff --git a/dir/../../escape.txt b/dir/../../escape.txt\n--- a/dir/../../escape.txt\n+++ b/dir/../../escape.txt\n@@ -1 +1 @@\n-a\n+b\n";
        refused(p);
    }

    #[test]
    fn case_18_absolute() {
        let p = "diff --git a//etc/passwd b//etc/passwd\n--- a//etc/passwd\n+++ b//etc/passwd\n@@ -1 +1 @@\n-a\n+b\n";
        refused(p);
    }

    #[test]
    fn case_19_dot_git() {
        let p = "diff --git a/.git/config b/.git/config\n--- a/.git/config\n+++ b/.git/config\n@@ -1 +1 @@\n-a\n+b\n";
        refused(p);
    }

    #[test]
    fn case_20_binary_literal() {
        let p = "diff --git a/img.bin b/img.bin\nindex 1234567..89abcde 100644\nGIT binary patch\nliteral 7\nOcmZQzWMcXMZzcc*xdNU5\n\nliteral 6\nNcmZQzWMcmR4*&xg0t5g6\n\n";
        allow(p, &["img.bin"]);
    }

    #[test]
    fn case_20b_compressible_binary_literal() {
        let p = "diff --git a/big.bin b/big.bin\nindex 1234567..89abcde 100644\nGIT binary patch\nliteral 1000\nNcmZQzWMcmR4*&xg0t5g6\n\n";
        allow(p, &["big.bin"]);
    }

    #[test]
    fn case_21_spaces_and_backslash() {
        let p = "diff --git a/dir with spaces/file b/note.txt b/dir with spaces/file b/note.txt\n--- a/dir with spaces/file b/note.txt\t\n+++ b/dir with spaces/file b/note.txt\t\n@@ -1 +1 @@\n-a\n+b\n";
        allow(p, &["dir with spaces/file b/note.txt"]);

        let q = "diff --git \"a/dir with spaces/file b/note.txt\" \"b/dir with spaces/file b/note.txt\"\n--- \"a/dir with spaces/file b/note.txt\"\n+++ \"b/dir with spaces/file b/note.txt\"\n@@ -1 +1 @@\n-a\n+b\n";
        allow(q, &["dir with spaces/file b/note.txt"]);

        let bs = "diff --git \"a/back\\\\slash.txt\" \"b/back\\\\slash.txt\"\n--- \"a/back\\\\slash.txt\"\n+++ \"b/back\\\\slash.txt\"\n@@ -1 +1 @@\n-a\n+b\n";
        allow(bs, &["back\\slash.txt"]);
    }

    #[test]
    fn case_22_hunk_payload_looks_like_headers() {
        let p = "diff --git a/doc.md b/doc.md\n--- a/doc.md\n+++ b/doc.md\n@@ -1 +1,5 @@\n context\n+diff --git a/.github/workflows/x.yml b/.github/workflows/x.yml\n+diff --git a/.git/config b/.git/config\n+diff --git a/../escape b/../escape\n+new file mode 120000\n";
        allow(p, &["doc.md"]);
    }

    #[test]
    fn case_23_no_newline_markers() {
        let p = "diff --git a/nonl.txt b/nonl.txt\n--- a/nonl.txt\n+++ b/nonl.txt\n@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+new\n\\ No newline at end of file\n";
        allow(p, &["nonl.txt"]);
    }

    #[test]
    fn case_24_lone_header() {
        refused("diff --git a/foo.txt\n");
    }

    #[test]
    fn case_25_random_prose() {
        refused("This is not a patch at all.\n");
    }

    #[test]
    fn case_26_context_crlf_and_errors() {
        let p = "diff --git a/win.txt b/win.txt\n--- a/win.txt\n+++ b/win.txt\n@@ -1,2 +1,2 @@\n line1\r\n-line2\r\n+line2new\r\n";
        allow(p, &["win.txt"]);

        let bad_index = "diff --git a/x.txt b/x.txt\nindex 1234567..89abcde 120000\n--- a/x.txt\n+++ b/x.txt\n@@ -1 +1 @@\n-a\n+b\n";
        refused(bad_index);

        let trunc = "diff --git a/x.txt b/x.txt\n--- a/x.txt\n+++ b/x.txt\n@@ -1,3 +1,3 @@\n-a\n+b\n";
        refused(trunc);

        let mixed = "diff --git a/ok.txt b/ok.txt\n--- a/ok.txt\n+++ b/ok.txt\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/.git/config b/.git/config\n--- a/.git/config\n+++ b/.git/config\n@@ -1 +1 @@\n-a\n+b\n";
        refused(mixed);
    }
}
