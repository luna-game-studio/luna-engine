use std::collections::HashMap;

/// Interned names (kinds, theme types, actions, locales, ...) as `u32` ids, a World resource.
/// Id 0 is the empty name. Ids are stable while the World lives.
pub struct UiNames {
    names: Vec<String>,
    ids: HashMap<String, u32>,
}

impl Default for UiNames {
    fn default() -> Self {
        UiNames {
            names: vec![String::new()],
            ids: HashMap::from([(String::new(), 0)]),
        }
    }
}

impl UiNames {
    pub fn intern(&mut self, name: &str) -> u32 {
        if let Some(&id) = self.ids.get(name) {
            return id;
        }
        let id = self.names.len() as u32;
        self.names.push(name.to_string());
        self.ids.insert(name.to_string(), id);
        id
    }

    /// The id of an already interned name.
    pub fn id(&self, name: &str) -> Option<u32> {
        self.ids.get(name).copied()
    }

    pub fn name(&self, id: u32) -> Option<&str> {
        self.names.get(id as usize).map(String::as_str)
    }
}
