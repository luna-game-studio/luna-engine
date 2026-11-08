use crate::{ComponentId, Entity};

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct Block([u8; 16]);

/// One component's values for every row of a table, 16-byte aligned.
pub(crate) struct Column {
    data: Vec<Block>,
    size: usize,
    pub ticks: Vec<u32>,
}

impl Column {
    fn new(size: usize) -> Self {
        Column {
            data: Vec::new(),
            size,
            ticks: Vec::new(),
        }
    }

    pub fn ptr_mut(&mut self) -> *mut u8 {
        self.data.as_mut_ptr() as *mut u8
    }

    pub fn row_ptr(&self, row: usize) -> *const u8 {
        // wrapping_add keeps zero-sized components on the (aligned) dangling pointer.
        (self.data.as_ptr() as *const u8).wrapping_add(row * self.size)
    }

    pub fn row_ptr_mut(&mut self, row: usize) -> *mut u8 {
        self.ptr_mut().wrapping_add(row * self.size)
    }

    /// Appends an uninitialized (zeroed) row; the caller writes it right after.
    fn push_row(&mut self, tick: u32) {
        let rows = self.ticks.len() + 1;
        let blocks = (rows * self.size).div_ceil(16);
        if blocks > self.data.len() {
            let cap = blocks.max(self.data.len() * 2);
            self.data.resize(cap, Block([0; 16]));
        }
        self.ticks.push(tick);
    }

    fn swap_remove(&mut self, row: usize) {
        let last = self.ticks.len() - 1;
        if row != last && self.size > 0 {
            // SAFETY: both rows are in bounds and distinct.
            let base = self.ptr_mut();
            unsafe {
                std::ptr::copy_nonoverlapping(
                    base.add(last * self.size),
                    base.add(row * self.size),
                    self.size,
                )
            };
        }
        self.ticks.swap_remove(row);
    }
}

pub(crate) struct Table {
    pub ids: Box<[ComponentId]>,
    pub columns: Vec<Column>,
    pub entities: Vec<Entity>,
    /// Sorted by component: the table whose set is this one's with that component added (if
    /// this table lacks it) or removed (if it has it).
    pub edges: Vec<(ComponentId, u32)>,
}

impl Table {
    pub fn new(ids: Box<[ComponentId]>, sizes: impl Iterator<Item = usize>) -> Self {
        Table {
            ids,
            columns: sizes.map(Column::new).collect(),
            entities: Vec::new(),
            edges: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn column_index(&self, id: ComponentId) -> Option<usize> {
        self.ids.binary_search(&id).ok()
    }

    pub fn column(&self, id: ComponentId) -> Option<&Column> {
        self.column_index(id).map(|i| &self.columns[i])
    }

    /// Adds a row with every column zeroed; returns its index.
    pub fn push(&mut self, e: Entity, tick: u32) -> usize {
        for c in &mut self.columns {
            c.push_row(tick);
        }
        self.entities.push(e);
        self.entities.len() - 1
    }

    /// Removes a row by swapping the last row in; returns the entity that moved into `row`.
    pub fn swap_remove(&mut self, row: usize) -> Option<Entity> {
        for c in &mut self.columns {
            c.swap_remove(row);
        }
        self.entities.swap_remove(row);
        self.entities.get(row).copied()
    }
}
