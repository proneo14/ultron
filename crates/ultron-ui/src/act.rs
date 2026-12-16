//! Acting on elements by id through UI Automation patterns.
//!
//! These never move the pointer or send keystrokes: they call the control's
//! own patterns (Invoke, Toggle, SelectionItem, ExpandCollapse, Value, Scroll).
//! When a control supports none of them, the caller gets
//! [`UiError::Unsupported`] and can fall back to a real mouse click at
//! [`crate::Bounds::center`] (that lives in `ultron-input`).

use ultron_core::ScrollDir;

use crate::UiError;

/// How an element was activated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activation {
    Invoked,
    Toggled,
    Selected,
    Expanded,
    Collapsed,
}

/// One scroll step on an axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    None,
    Back,
    Forward,
}

/// Map a scroll direction to (horizontal, vertical) steps.
pub fn scroll_steps(dir: ScrollDir) -> (Step, Step) {
    match dir {
        ScrollDir::Up => (Step::None, Step::Back),
        ScrollDir::Down => (Step::None, Step::Forward),
        ScrollDir::Left => (Step::Back, Step::None),
        ScrollDir::Right => (Step::Forward, Step::None),
    }
}

/// Refuse writes the action layer must never do, whatever the planner says.
pub fn check_writable(node: &crate::UiNode) -> Result<(), UiError> {
    if node.password {
        return Err(UiError::Refused(format!("{} is a password field", node.id)));
    }
    if node.disabled {
        return Err(UiError::Refused(format!("{} is disabled", node.id)));
    }
    Ok(())
}

#[cfg(windows)]
mod win_impl {
    use uiautomation::patterns::{
        UIExpandCollapsePattern, UIInvokePattern, UIScrollPattern, UISelectionItemPattern, UITogglePattern,
        UIValuePattern,
    };
    use uiautomation::types::{ExpandCollapseState, ScrollAmount};
    use uiautomation::UIElement;
    use ultron_core::ScrollDir;

    use super::{check_writable, scroll_steps, Activation, Step};
    use crate::{Snapshot, UiError};

    fn scroll_amount(step: Step) -> ScrollAmount {
        match step {
            Step::None => ScrollAmount::NoAmount,
            Step::Back => ScrollAmount::SmallDecrement,
            Step::Forward => ScrollAmount::SmallIncrement,
        }
    }

    fn ua(e: uiautomation::Error) -> UiError {
        UiError::Automation(e.to_string())
    }

    impl Snapshot {
        fn live(&self, id: &str) -> Result<(&crate::UiNode, &UIElement), UiError> {
            let node = self.tree.find(id).ok_or_else(|| UiError::NoElement(id.to_owned()))?;
            let el = self.element(id).ok_or_else(|| UiError::NoElement(id.to_owned()))?;
            Ok((node, el))
        }

        /// Activate an element the way its control expects: invoke a button,
        /// toggle a checkbox, select a list item, expand or collapse a menu.
        pub fn activate(&self, id: &str) -> Result<Activation, UiError> {
            let (node, el) = self.live(id)?;
            if node.disabled {
                return Err(UiError::Refused(format!("{id} is disabled")));
            }
            if let Ok(p) = el.get_pattern::<UIInvokePattern>() {
                p.invoke().map_err(ua)?;
                return Ok(Activation::Invoked);
            }
            if let Ok(p) = el.get_pattern::<UITogglePattern>() {
                p.toggle().map_err(ua)?;
                return Ok(Activation::Toggled);
            }
            if let Ok(p) = el.get_pattern::<UISelectionItemPattern>() {
                p.select().map_err(ua)?;
                return Ok(Activation::Selected);
            }
            if let Ok(p) = el.get_pattern::<UIExpandCollapsePattern>() {
                return match p.get_state().map_err(ua)? {
                    ExpandCollapseState::Expanded | ExpandCollapseState::PartiallyExpanded => {
                        p.collapse().map_err(ua)?;
                        Ok(Activation::Collapsed)
                    }
                    _ => {
                        p.expand().map_err(ua)?;
                        Ok(Activation::Expanded)
                    }
                };
            }
            Err(UiError::Unsupported(format!("{id} ({}) has no invoke/toggle/select/expand pattern", node.role)))
        }

        /// Replace an element's text through its Value pattern.
        pub fn set_value(&self, id: &str, text: &str) -> Result<(), UiError> {
            let (node, el) = self.live(id)?;
            check_writable(node)?;
            // The live element may have become a password field since the snapshot.
            if el.is_password().unwrap_or(false) {
                return Err(UiError::Refused(format!("{id} is a password field")));
            }
            let p = el
                .get_pattern::<UIValuePattern>()
                .map_err(|_| UiError::Unsupported(format!("{id} ({}) has no value pattern", node.role)))?;
            if p.is_readonly().unwrap_or(false) {
                return Err(UiError::Refused(format!("{id} is read-only")));
            }
            p.set_value(text).map_err(ua)
        }

        /// Current text of an element with a Value pattern (never for password fields).
        pub fn get_value(&self, id: &str) -> Result<String, UiError> {
            let (node, el) = self.live(id)?;
            if node.password || el.is_password().unwrap_or(false) {
                return Err(UiError::Refused(format!("{id} is a password field")));
            }
            let p = el
                .get_pattern::<UIValuePattern>()
                .map_err(|_| UiError::Unsupported(format!("{id} has no value pattern")))?;
            p.get_value().map_err(ua)
        }

        /// Give an element the keyboard focus.
        pub fn focus(&self, id: &str) -> Result<(), UiError> {
            let (_, el) = self.live(id)?;
            el.set_focus().map_err(ua)
        }

        /// Scroll an element `amount` small steps through its Scroll pattern.
        pub fn scroll(&self, id: &str, dir: ScrollDir, amount: u32) -> Result<(), UiError> {
            let (node, el) = self.live(id)?;
            let p = el
                .get_pattern::<UIScrollPattern>()
                .map_err(|_| UiError::Unsupported(format!("{id} ({}) has no scroll pattern", node.role)))?;
            let (h, v) = scroll_steps(dir);
            for _ in 0..amount {
                p.scroll(scroll_amount(h), scroll_amount(v)).map_err(ua)?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bounds, UiNode};

    fn node(password: bool, disabled: bool) -> UiNode {
        UiNode {
            id: "e3".into(),
            role: "edit".into(),
            name: "Field".into(),
            value: None,
            disabled,
            focused: false,
            password,
            bounds: Bounds::new(0, 0, 10, 10),
            children: vec![],
        }
    }

    #[test]
    fn scroll_directions_map_to_axes() {
        assert_eq!(scroll_steps(ScrollDir::Up), (Step::None, Step::Back));
        assert_eq!(scroll_steps(ScrollDir::Down), (Step::None, Step::Forward));
        assert_eq!(scroll_steps(ScrollDir::Left), (Step::Back, Step::None));
        assert_eq!(scroll_steps(ScrollDir::Right), (Step::Forward, Step::None));
    }

    #[test]
    fn password_fields_are_never_writable() {
        assert!(matches!(check_writable(&node(true, false)), Err(UiError::Refused(_))));
    }

    #[test]
    fn disabled_fields_are_not_writable() {
        assert!(matches!(check_writable(&node(false, true)), Err(UiError::Refused(_))));
    }

    #[test]
    fn normal_fields_are_writable() {
        assert!(check_writable(&node(false, false)).is_ok());
    }
}
