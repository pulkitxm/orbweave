use std::collections::HashSet;
use std::rc::Rc;

use super::document::Document;
use super::object::{Dict, Object};

const MAX_PAGES: usize = 100_000;
const MAX_WAITING: usize = 1_000_000;

pub(super) struct Page {
    pub(super) dict: Dict,
    pub(super) resources: Rc<Dict>,
}

pub(super) struct Pages<'d> {
    document: &'d Document<'d>,
    waiting: Vec<(Object, Rc<Dict>)>,
    opened: HashSet<u32>,
    pages: usize,
}

impl<'d> Pages<'d> {
    pub(super) fn of_tree(document: &'d Document<'d>) -> Self {
        let top = document.root().map(|root| root.get(b"Pages").clone());
        Self::from(document, top.into_iter().collect())
    }

    pub(super) fn of_objects(document: &'d Document<'d>) -> Self {
        Self::from(document, document.of_type(b"Page").into_iter().map(Object::Reference).collect())
    }

    fn from(document: &'d Document<'d>, nodes: Vec<Object>) -> Self {
        let waiting = nodes.into_iter().rev().map(|node| (node, Rc::default())).collect();
        Self { document, waiting, opened: HashSet::new(), pages: 0 }
    }
}

impl Iterator for Pages<'_> {
    type Item = Page;

    fn next(&mut self) -> Option<Page> {
        while let Some((node, inherited)) = self.waiting.pop() {
            if self.pages >= MAX_PAGES || self.waiting.len() > MAX_WAITING {
                self.document.budget.exhaust();
            }
            if self.document.budget.exhausted() {
                return None;
            }
            let object = self.document.resolve(&node);
            let Some(dict) = object.dict() else { continue };
            let resources = match self.document.get(dict, b"Resources").dict() {
                Some(own) => Rc::new(own.clone()),
                None => inherited,
            };
            if let Some(kids) = self.document.get(dict, b"Kids").array() {
                let first = match node {
                    Object::Reference(number) => self.opened.insert(number),
                    _ => true,
                };
                if first {
                    self.waiting.extend(kids.iter().rev().map(|kid| (kid.clone(), resources.clone())));
                }
                continue;
            }
            self.pages += 1;
            return Some(Page { dict: dict.clone(), resources });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::budget::Budget;
    use super::super::testing::Builder;
    use super::*;

    fn marks(objects: &[&str]) -> Vec<(Option<i64>, Option<i64>)> {
        let mut builder = Builder::default();
        let root = builder.object("<< /Type /Catalog /Pages 2 0 R >>".into());
        for object in objects {
            builder.object((*object).into());
        }
        let data = builder.classic(root, "");
        let budget = Budget::new(Duration::from_secs(60));
        let document = Document::open(&data, &budget).expect("a document");
        Pages::of_tree(&document).map(|page| (page.dict.get(b"M").int(), page.resources.get(b"R").int())).collect()
    }

    #[test]
    fn pages_come_in_order_and_inherit_resources() {
        let read = marks(&[
            "<< /Kids [3 0 R 4 0 R << /Type /Page /M 9 >>] /Resources << /R 1 >> >>",
            "<< /Kids [5 0 R 6 0 R] /Resources << /R 2 >> >>",
            "<< /Type /Page /M 3 >>",
            "<< /Type /Page /M 1 >>",
            "<< /Type /Page /M 2 /Resources << /R 3 >> >>",
        ]);
        assert_eq!(read, [(Some(1), Some(2)), (Some(2), Some(3)), (Some(3), Some(1)), (Some(9), Some(1))]);
    }

    #[test]
    fn a_tree_that_contains_itself_ends() {
        let read = marks(&["<< /Kids [2 0 R 3 0 R 2 0 R] >>", "<< /Kids [4 0 R 2 0 R 3 0 R] >>", "<< /M 1 >>"]);
        assert_eq!(read, [(Some(1), None)]);
    }

    #[test]
    fn page_objects_are_found_without_a_tree() {
        let mut builder = Builder::default();
        builder.object("<< /Type /Page /M 1 >>".into());
        builder.object("<< /Type /Font >>".into());
        builder.object("<< /Type /Page /M 2 >>".into());
        let data = builder.classic(9, "");
        let budget = Budget::new(Duration::from_secs(60));
        let document = Document::open(&data, &budget).expect("a document");
        assert_eq!(Pages::of_tree(&document).count(), 0);
        assert_eq!(Pages::of_objects(&document).count(), 2);
    }
}
