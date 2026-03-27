use std::fmt;

/// A grid of numeric values representing one frame.
/// QR grids use 0/1; codec frames may use any i32 range.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    data: Vec<Vec<i32>>,
}

impl Frame {
    /// Create a new frame with the given dimensions, filled with zeros.
    pub fn new(width: usize, height: usize) -> Self {
        Self { data: vec![vec![0i32; width]; height] }
    }

    /// Create a frame filled with a constant value.
    pub fn filled(width: usize, height: usize, value: i32) -> Self {
        Self { data: vec![vec![value; width]; height] }
    }

    /// Create a frame from raw data (row-major).
    pub fn from_data(data: Vec<Vec<i32>>) -> Self {
        Self { data }
    }

    /// Frame width (number of columns).
    pub fn width(&self) -> usize {
        self.data.first().map_or(0, |row| row.len())
    }

    /// Frame height (number of rows).
    pub fn height(&self) -> usize {
        self.data.len()
    }

    /// Get the value at (row, col).
    pub fn get(&self, row: usize, col: usize) -> i32 {
        self.data[row][col]
    }

    /// Set the value at (row, col).
    pub fn set(&mut self, row: usize, col: usize, value: i32) {
        self.data[row][col] = value;
    }

    /// Whether the module at (row, col) is dark (nonzero → dark in QR context).
    pub fn is_dark(&self, row: usize, col: usize) -> bool {
        self.data[row][col] != 0
    }

    /// Convert to binary frame: nonzero → 1, zero → 0.
    pub fn to_binary(&self) -> Frame {
        let data = self.data.iter().map(|row| {
            row.iter().map(|&v| if v != 0 { 1 } else { 0 }).collect()
        }).collect();
        Frame { data }
    }

    /// Get a reference to the underlying data.
    pub fn data(&self) -> &Vec<Vec<i32>> {
        &self.data
    }

    /// Get a mutable reference to the underlying data.
    pub fn data_mut(&mut self) -> &mut Vec<Vec<i32>> {
        &mut self.data
    }
}

impl fmt::Display for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for row in &self.data {
            for &val in row {
                if val != 0 { write!(f, "██")?; } else { write!(f, "  ")?; }
            }
            writeln!(f)?;
        }
        Ok(())
    }
}
