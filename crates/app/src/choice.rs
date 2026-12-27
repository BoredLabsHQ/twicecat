use std::fmt;

/// An entry of a drop-down. Two entries are the same when their IDs are, so the
/// chosen one is found after its label changed. `Debug` hides the label: it can
/// be the user's own text.
#[derive(Clone)]
pub struct Choice<T> {
    pub id: T,
    pub label: String,
}

impl<T: PartialEq> PartialEq for Choice<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T> fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

impl<T: fmt::Debug> fmt::Debug for Choice<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Choice").field(&self.id).finish()
    }
}

/// A menu of devices and its chosen entry. `None` is the system's default. A
/// saved device that is not connected stays in the menu, named by `missing`.
pub fn device_menu<Id: Clone + PartialEq>(
    devices: impl Iterator<Item = Choice<Option<Id>>>,
    chosen: Option<&Id>,
    missing: impl FnOnce(&Id) -> String,
) -> (Vec<Choice<Option<Id>>>, Choice<Option<Id>>) {
    let mut menu = vec![Choice {
        id: None,
        label: "System default".to_owned(),
    }];
    menu.extend(devices);
    let selected = match menu.iter().find(|c| c.id.as_ref() == chosen) {
        Some(found) => found.clone(),
        None => {
            let gone = Choice {
                id: chosen.cloned(),
                label: chosen.map(missing).unwrap_or_default(),
            };
            menu.push(gone.clone());
            gone
        }
    };
    (menu, selected)
}
