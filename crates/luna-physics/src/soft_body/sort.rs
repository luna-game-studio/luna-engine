//! The reference engine's sorting and heap routines. Its orderings are not total (equal keys keep
//! whatever order these produce), so building constraints in the same order needs the same
//! algorithms, not the standard library's.

/// Insertion sort (stable), used for up to 32 elements.
pub(crate) fn insertion_sort<T: Copy>(v: &mut [T], less: &mut impl FnMut(&T, &T) -> bool) {
    for i in 1..v.len() {
        let x = v[i];
        let mut j = i;
        if less(&x, &v[0]) {
            v.copy_within(0..i, 1);
            j = 0;
        } else {
            while less(&x, &v[j - 1]) {
                v[j] = v[j - 1];
                j -= 1;
            }
        }
        v[j] = x;
    }
}

fn median_of_three<T>(
    v: &mut [T],
    first: usize,
    middle: usize,
    last: usize,
    less: &mut impl FnMut(&T, &T) -> bool,
) {
    if less(&v[middle], &v[first]) {
        v.swap(first, middle);
    }
    if less(&v[last], &v[first]) {
        v.swap(first, last);
    }
    if less(&v[last], &v[middle]) {
        v.swap(middle, last);
    }
}

fn ninther<T>(
    v: &mut [T],
    first: usize,
    middle: usize,
    last: usize,
    less: &mut impl FnMut(&T, &T) -> bool,
) {
    let diff = (last - first) >> 3;
    let two_diff = diff << 1;
    let mid1 = first + diff;
    median_of_three(v, first, mid1, first + two_diff, less);
    median_of_three(v, middle - diff, middle, middle + diff, less);
    let mid3 = last - diff;
    median_of_three(v, last - two_diff, mid3, last, less);
    median_of_three(v, mid1, middle, mid3, less);
}

/// Quick sort with a ninther pivot, insertion sort below 33 elements (not stable).
pub(crate) fn quick_sort<T: Copy>(v: &mut [T], less: &mut impl FnMut(&T, &T) -> bool) {
    let (mut begin, mut end) = (0, v.len());
    loop {
        let n = end - begin;
        if n < 2 {
            return;
        }
        if n <= 32 {
            insertion_sort(&mut v[begin..end], less);
            return;
        }
        let pivot_index = begin + ((n - 1) >> 1);
        ninther(v, begin, pivot_index, end - 1, less);
        let pivot = v[pivot_index];
        let (mut i, mut j) = (begin, end);
        loop {
            while less(&v[i], &pivot) {
                i += 1;
            }
            j -= 1;
            while less(&pivot, &v[j]) {
                j -= 1;
            }
            if i >= j {
                break;
            }
            v.swap(i, j);
            i += 1;
        }
        j += 1;
        // Recurse into the smaller half, loop on the bigger one.
        if j - begin < end - j {
            quick_sort(&mut v[begin..j], less);
            begin = j;
        } else {
            quick_sort(&mut v[j..end], less);
            end = j;
        }
    }
}

/// Moves the last element of `v` up into the max heap formed by the elements before it.
pub(crate) fn heap_push<T>(v: &mut [T], less: impl Fn(&T, &T) -> bool) {
    let mut current = v.len() - 1;
    while current > 0 {
        let parent = (current - 1) >> 1;
        if !less(&v[parent], &v[current]) {
            break;
        }
        v.swap(parent, current);
        current = parent;
    }
}

/// Moves the largest element of the max heap `v` to the end and restores the heap before it.
pub(crate) fn heap_pop<T>(v: &mut [T], less: impl Fn(&T, &T) -> bool) {
    let count = v.len() - 1;
    v.swap(count, 0);
    let mut largest = 0;
    loop {
        let mut child = (largest << 1) + 1;
        if child >= count {
            break;
        }
        let prev_largest = largest;
        if less(&v[largest], &v[child]) {
            largest = child;
        }
        child += 1;
        if child < count && less(&v[largest], &v[child]) {
            largest = child;
        }
        if prev_largest == largest {
            break;
        }
        v.swap(prev_largest, largest);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TestRandom;

    #[test]
    fn quick_sort_sorts_and_keeps_equal_keys_in_insertion_order_for_small_inputs() {
        let mut rng = TestRandom::new(7);
        for n in [0, 1, 5, 32, 33, 100, 1000] {
            let mut v: Vec<(u32, u32)> =
                (0..n).map(|i| ((rng.next_u64() % 10) as u32, i)).collect();
            quick_sort(&mut v, &mut |a, b| a.0 < b.0);
            assert!(v.windows(2).all(|w| w[0].0 <= w[1].0));
            if n <= 32 {
                assert!(v.windows(2).all(|w| w[0].0 < w[1].0 || w[0].1 < w[1].1));
            }
        }
    }

    #[test]
    fn heap_pops_largest_first() {
        let mut rng = TestRandom::new(3);
        let mut heap = Vec::new();
        for _ in 0..200 {
            heap.push(rng.next_u64() % 50);
            heap_push(&mut heap, |a, b| a < b);
        }
        let mut last = u64::MAX;
        while !heap.is_empty() {
            heap_pop(&mut heap, |a, b| a < b);
            let top = heap.pop().unwrap();
            assert!(top <= last);
            last = top;
        }
    }
}
