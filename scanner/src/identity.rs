//! Who is who: one person often commits under several names and emails
//! (laravel/framework has no .mailmap; Taylor Otwell appears with 3 identities).
//! After .mailmap, identities are merged with union-find over
//!   email  <->  normalised name  <->  GitHub noreply login
//! and each cluster is keyed by its most frequent normalised name.
//! Two different people with exactly the same name are merged too (as `git shortlog` does).

use std::collections::HashMap;

/// "Taylor Otwell" / "taylorotwell" -> "taylorotwell"; None for unusable names.
pub fn norm_name(name: &str) -> Option<String> {
    let n: String = name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    const GENERIC: &[&str] = &["unknown", "root", "admin", "administrator", "user", "nobody", "system", "noreply", "none"];
    (n.chars().count() >= 3 && !GENERIC.contains(&n.as_str())).then_some(n)
}

/// "463230+taylorotwell@users.noreply.github.com" -> "taylorotwell"
pub fn noreply_login(email: &str) -> Option<String> {
    let local = email.to_lowercase().strip_suffix("@users.noreply.github.com")?.to_string();
    let login = local.rsplit('+').next()?.to_string();
    norm_name(&login)
}

struct Uf(Vec<usize>);
impl Uf {
    fn find(&mut self, x: usize) -> usize {
        let mut r = x;
        while self.0[r] != r {
            r = self.0[r];
        }
        let mut x = x;
        while self.0[x] != r {
            let next = self.0[x];
            self.0[x] = r;
            x = next;
        }
        r
    }
    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a] = b;
        }
    }
}

/// Map every (name, email) seen in `people` (one entry per commit, bots excluded by the
/// caller) to a stable person key. Unknown pairs fall back to email / name keys.
pub struct Identities {
    key_of_email: HashMap<String, String>,
    key_of_name: HashMap<String, String>,
}

impl Identities {
    pub fn build<'a>(people: impl Iterator<Item = (&'a str, &'a str)>) -> Self {
        let mut ids: HashMap<String, usize> = HashMap::new();
        let mut uf = Uf(Vec::new());
        let node = |k: String, ids: &mut HashMap<String, usize>, uf: &mut Uf| -> usize {
            *ids.entry(k).or_insert_with(|| {
                uf.0.push(uf.0.len());
                uf.0.len() - 1
            })
        };
        let mut name_count: HashMap<String, usize> = HashMap::new();
        let mut emails: Vec<(String, usize)> = Vec::new();
        for (name, email) in people {
            let e = email.to_lowercase();
            let en = node(format!("e:{e}"), &mut ids, &mut uf);
            if let Some(n) = norm_name(name) {
                let nn = node(format!("n:{n}"), &mut ids, &mut uf);
                uf.union(en, nn);
                *name_count.entry(n).or_default() += 1;
            }
            if let Some(login) = noreply_login(&e) {
                let ln = node(format!("n:{login}"), &mut ids, &mut uf);
                uf.union(en, ln);
            }
            emails.push((e, en));
        }
        // label each cluster with its most frequent normalised name
        let mut best: HashMap<usize, (usize, String)> = HashMap::new();
        for (n, c) in &name_count {
            let root = uf.find(ids[&format!("n:{n}")]);
            let b = best.entry(root).or_insert((0, String::new()));
            if *c > b.0 || (*c == b.0 && *n < b.1) {
                *b = (*c, n.clone());
            }
        }
        let label = |root: usize, fallback: &str, best: &HashMap<usize, (usize, String)>| match best.get(&root) {
            Some((_, n)) => format!("n:{n}"),
            None => format!("e:{fallback}"),
        };
        let mut key_of_email = HashMap::new();
        for (e, en) in emails {
            let root = uf.find(en);
            key_of_email.insert(e.clone(), label(root, &e, &best));
        }
        let mut key_of_name = HashMap::new();
        for n in name_count.keys() {
            let root = uf.find(ids[&format!("n:{n}")]);
            key_of_name.insert(n.clone(), label(root, n, &best));
        }
        Identities { key_of_email, key_of_name }
    }

    pub fn key(&self, name: &str, email: &str) -> String {
        let e = email.to_lowercase();
        if let Some(k) = self.key_of_email.get(&e) {
            return k.clone();
        }
        if let Some(k) = norm_name(name).and_then(|n| self.key_of_name.get(&n)) {
            return k.clone();
        }
        if let Some(l) = noreply_login(&e).and_then(|l| self.key_of_name.get(&l)) {
            return l.clone();
        }
        match norm_name(name) {
            Some(n) => format!("n:{n}"),
            None => format!("e:{e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_one_person_with_three_identities() {
        let commits = [
            ("Taylor Otwell", "taylorotwell@gmail.com"),
            ("Taylor Otwell", "taylor@laravel.com"),
            ("taylorotwell", "463230+taylorotwell@users.noreply.github.com"),
            ("Graham Campbell", "graham@alt-three.com"),
            ("root", "root@localhost"),
        ];
        let id = Identities::build(commits.iter().copied());
        let t = id.key("Taylor Otwell", "taylorotwell@gmail.com");
        assert_eq!(t, "n:taylorotwell");
        assert_eq!(id.key("Taylor Otwell", "taylor@laravel.com"), t);
        assert_eq!(id.key("taylorotwell", "463230+taylorotwell@users.noreply.github.com"), t);
        assert_ne!(id.key("Graham Campbell", "graham@alt-three.com"), t);
        // generic names never merge people
        assert_eq!(id.key("root", "root@localhost"), "e:root@localhost");
        // a co-author seen only in a trailer resolves through the name
        assert_eq!(id.key("Taylor Otwell", "other@example.com"), t);
    }
}
