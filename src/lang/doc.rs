//! `Javadoc`/`KDoc` → summary, description, block tags.
//!
//! The lexer keeps the raw comment; this turns it into the text the OpenAPI document uses,
//! and into the tags that change the document — notably `@ignore`, which drops a member
//! or a schema property.

/// One block tag: `@param page 分页页码`, `@ignore 内部接口`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Doc {
    /// First sentence or line: OpenAPI `summary`.
    pub summary: String,
    /// Everything between the summary and the first block tag: `description`.
    pub body: String,
    pub tags: Vec<Tag>,
}

impl Doc {
    /// Parses a raw comment, delimiters included.
    pub fn parse(raw: &str) -> Doc {
        let lines = clean(raw);
        let mut doc = Doc::default();
        let mut tag: Option<Tag> = None;
        let mut head: Vec<String> = Vec::new();
        for line in lines {
            if let Some(rest) = line.strip_prefix('@') {
                if let Some(prev) = tag.take() {
                    doc.tags.push(prev);
                }
                let (name, value) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                tag = Some(Tag { name: name.to_string(), value: value.trim().to_string() });
                continue;
            }
            if line.trim().is_empty() && tag.is_none() {
                // A run of blank comment lines is one paragraph break, not several.
                if !head.last().is_some_and(|last| last.is_empty()) {
                    head.push(String::new());
                }
                continue;
            }
            match &mut tag {
                Some(t) => {
                    if !t.value.is_empty() {
                        t.value.push(' ');
                    }
                    t.value.push_str(line.trim());
                }
                None => head.push(line.trim().to_string()),
            }
        }
        if let Some(prev) = tag {
            doc.tags.push(prev);
        }
        let paragraph = head.join("\n").trim().to_string();
        let (summary, body) = split_summary(&paragraph);
        doc.summary = summary;
        doc.body = body;
        doc
    }

    pub fn has(&self, name: &str) -> bool {
        self.tags.iter().any(|t| t.name == name)
    }

    pub fn tag(&self, name: &str) -> Option<&str> {
        self.tags.iter().find(|t| t.name == name).map(|t| t.value.as_str())
    }

    /// `@param name description` pairs.
    pub fn params(&self) -> Vec<(String, String)> {
        self.tags
            .iter()
            .filter(|t| t.name == "param")
            .filter_map(|t| {
                let (name, rest) = t.value.split_once(' ')?;
                Some((name.to_string(), rest.trim().to_string()))
            })
            .collect()
    }

    /// `@return` text, the Kotlin spelling of a response description.
    pub fn returns(&self) -> Option<&str> {
        self.tag("return").or_else(|| self.tag("returns"))
    }

    /// `@ignore [reason]`: the member must not reach the document.
    pub fn ignored(&self) -> bool {
        self.has("ignore")
    }

    /// The reason given for `@ignore`, when the author wrote one.
    pub fn ignore_reason(&self) -> Option<&str> {
        self.tag("ignore").filter(|v| !v.is_empty())
    }

    /// Summary plus body: the Markdown a schema or operation shows as its description.
    pub fn describe(&self) -> String {
        match (self.summary.is_empty(), self.body.is_empty()) {
            (true, true) => String::new(),
            (true, false) | (false, true) => {
                if self.summary.is_empty() {
                    self.body.clone()
                } else {
                    self.summary.clone()
                }
            }
            (false, false) => format!("{}\n\n{}", self.summary, self.body),
        }
    }
}

/// Comment body with delimiters and per-line `*`/`//` markers removed.
fn clean(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if raw.starts_with("///") {
        for line in raw.lines() {
            out.push(line.trim_start_matches('/').trim_start().to_string());
        }
        return out;
    }
    let body =
        raw.strip_prefix("/**").or_else(|| raw.strip_prefix("/*")).unwrap_or(raw).strip_suffix("*/").unwrap_or(raw);
    for line in body.lines() {
        let line = line.trim();
        // A paragraph marker is stripped with the one space the text keeps after it.
        let line = match line.strip_prefix('*') {
            Some(rest) => rest.strip_prefix(' ').unwrap_or(rest),
            None => line,
        };
        out.push(line.to_string());
    }
    // Drop the leading blank line and the trailing indent of `/**\n * text\n */`.
    while out.first().is_some_and(|l| l.trim().is_empty()) {
        out.remove(0);
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out
}

/// Splits the leading sentence from the rest: a period counts only before a space or the end,
/// so `v1.2 接口` stays one summary.
fn split_summary(text: &str) -> (String, String) {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut cut = None;
    for (n, &(i, c)) in chars.iter().enumerate() {
        if c == '\n' {
            cut = Some(i);
            break;
        }
        if (c == '.' || c == '。') && chars.get(n + 1).is_none_or(|&(_, x)| x.is_whitespace()) {
            cut = Some(i + c.len_utf8());
            break;
        }
    }
    let cut = cut.unwrap_or(text.len()).min(text.len());
    (text[..cut].trim().to_string(), text[cut..].trim().to_string())
}
