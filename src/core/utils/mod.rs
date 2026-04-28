pub mod adaptive_value_provider;
pub mod io;
pub mod merkle_tree;
pub mod misc;
pub mod multihash;
pub mod stats;
pub mod version;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use rayon::iter::{IntoParallelIterator, ParallelIterator};

pub fn parallel_topological_sort(graph: &[Vec<usize>]) -> Result<Vec<usize>, String> {
    let num_nodes = graph.len();
    let in_degree = Arc::new(Mutex::new(vec![0; num_nodes]));
    let graph = Arc::new(graph.to_vec());

    // Step 1: Initialize in-degree using parallel iteration
    (0..num_nodes)
        .into_par_iter()
        .try_for_each(|node| -> Result<(), String> {
            for &dest in &graph[node] {
                let mut in_deg = in_degree.lock().map_err(|_| "Failed to lock in_degree")?;
                in_deg[dest] += 1;
            }
            Ok(())
        })?;

    // Step 2: Determine initial layer (nodes with zero in-degree)
    let queue = Arc::new(Mutex::new(VecDeque::new()));
    {
        let in_deg = in_degree.lock().map_err(|_| "Failed to lock in_degree")?;
        let mut queue_lock = queue.lock().map_err(|_| "Failed to lock queue")?;
        for (i, &degree) in in_deg.iter().enumerate() {
            if degree == 0 {
                queue_lock.push_back(i);
            }
        }
    }

    let mut sorted = Vec::new();

    // Step 3: Process layers in parallel
    while !queue.lock().map_err(|_| "Failed to lock queue")?.is_empty() {
        let current_layer = {
            let mut queue_lock = queue.lock().map_err(|_| "Failed to lock queue")?;
            queue_lock.drain(..).collect::<Vec<_>>()
        };

        let cloned_layer = current_layer.clone(); // Clone for `into_par_iter`
        cloned_layer
            .into_par_iter()
            .try_for_each(|node| -> Result<(), String> {
                let mut in_deg = in_degree.lock().map_err(|_| "Failed to lock in_degree")?;
                let mut queue_lock = queue.lock().map_err(|_| "Failed to lock queue")?;
                for &neighbor in &graph[node] {
                    in_deg[neighbor] -= 1;
                    if in_deg[neighbor] == 0 {
                        queue_lock.push_back(neighbor);
                    }
                }
                Ok(())
            })?;

        sorted.extend(current_layer); // Use original `current_layer` here
    }

    // Step 4: Check for cycles
    if sorted.len() == num_nodes {
        Ok(sorted)
    } else {
        Err("Cycle detected in the graph".to_string())
    }
}
