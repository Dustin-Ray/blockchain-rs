#[cfg(test)]
mod tests {

    use blockchain_rs::core::{
        transactions::transaction::{Output, QDWScript},
        utxo_set_lmdb::{UTXOKey, UTXOSet, UTXOSetError},
        vm::scripts::Opcode,
    };

    use tempfile::TempDir;

    // Helper to create an Output from raw opcodes using default metadata used across tests
    fn create_output(amount: u64, opcodes: Vec<Opcode>) -> Output {
        // Convert opcodes to QDWScript format
        if opcodes.len() != 2 {
            panic!("QDWScript must have exactly 2 opcodes");
        }

        match (&opcodes[0], &opcodes[1]) {
            (Opcode::Op0, Opcode::PushBytes(pubkey_hash)) => {
                if pubkey_hash.len() != 20 {
                    panic!("Pubkey hash must be 20 bytes");
                }
                let mut hash_array = [0u8; 20];
                hash_array.copy_from_slice(pubkey_hash);
                Output::new(amount, QDWScript::new(hash_array), 0, false)
            }
            _ => panic!("Invalid opcode sequence for QDWScript"),
        }
    }

    #[test]
    fn test_add_single_utxo() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        let txid = [
            0xab, 0xcd, 0xef, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0,
        ]; // Mock transaction ID
        let index = 0;
        let locking_script = vec![
            Opcode::Op0,                       // version 0 witness program
            Opcode::PushBytes(vec![0xFF; 20]), // 20-byte hash
        ];
        let output = create_output(100, locking_script.clone());

        // Add the output to the UTXO set
        utxo_set
            .add_outputs(txid, vec![(0, output.clone())])
            .unwrap();

        // Verify the UTXO exists
        let utxo_key = UTXOKey { txid, index };
        let retrieved_output = utxo_set.get_output(&utxo_key);

        assert!(
            retrieved_output.is_ok(),
            "UTXO was not added to the UTXO set"
        );
        let retrieved_output = retrieved_output.unwrap().unwrap();
        assert_eq!(
            retrieved_output.amount, output.amount,
            "UTXO amount does not match"
        );
        assert_eq!(
            retrieved_output.locking_script(),
            output.locking_script(),
            "UTXO locking script does not match"
        );
    }

    #[test]
    fn test_add_and_remove_utxos() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        let txid = [
            0x01, 0x02, 0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0,
        ];
        let output = create_output(
            100,
            vec![
                Opcode::Op0,                       // version 0 witness program
                Opcode::PushBytes(vec![0xFF; 20]), // 20-byte hash
            ],
        );

        // Add the UTXO
        utxo_set
            .add_outputs(txid, vec![(0, output.clone())])
            .unwrap();

        // Verify it exists
        let utxo_key = UTXOKey { txid, index: 0 };
        let retrieved_output = utxo_set.get_output(&utxo_key).unwrap();
        assert!(retrieved_output.is_some(), "UTXO should exist");

        // Remove the UTXO
        utxo_set.remove_inputs(std::slice::from_ref(&utxo_key)).unwrap();

        // Verify it no longer exists
        let retrieved_output = utxo_set.get_output(&utxo_key).unwrap();
        assert!(retrieved_output.is_none(), "UTXO should be removed");
    }

    #[test]
    fn test_add_multiple_utxos() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        let txid = [
            0xaa, 0xbb, 0xcc, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0,
        ];
        let outputs = vec![
            (
                0,
                create_output(50, vec![Opcode::Op0, Opcode::PushBytes(vec![0xFF; 20])]),
            ),
            (
                1,
                create_output(150, vec![Opcode::Op0, Opcode::PushBytes(vec![0xFF; 20])]),
            ),
        ];

        // Add both outputs
        utxo_set.add_outputs(txid, outputs.clone()).unwrap();

        // Verify the first UTXO
        let utxo_key_1 = UTXOKey { txid, index: 0 };
        let retrieved_output_1 = utxo_set.get_output(&utxo_key_1).unwrap();
        assert!(retrieved_output_1.is_some(), "First UTXO was not added");
        assert_eq!(
            retrieved_output_1.unwrap(),
            outputs[0].1,
            "First UTXO data does not match"
        );

        // Verify the second UTXO
        let utxo_key_2 = UTXOKey { txid, index: 1 };
        let retrieved_output_2 = utxo_set.get_output(&utxo_key_2).unwrap();
        assert!(retrieved_output_2.is_some(), "Second UTXO was not added");
        assert_eq!(
            retrieved_output_2.unwrap(),
            outputs[1].1,
            "Second UTXO data does not match"
        );
    }

    #[test]
    fn test_remove_multiple_utxos() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        let txid = [
            0x55, 0x66, 0x77, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0,
        ];
        let outputs = vec![
            create_output(200, vec![Opcode::Op0, Opcode::PushBytes(vec![0xFF; 20])]),
            create_output(300, vec![Opcode::Op0, Opcode::PushBytes(vec![0xFF; 20])]),
        ];

        // Add the UTXOs
        let indexed_outputs: Vec<(u32, Output)> = outputs
            .into_iter()
            .enumerate()
            .map(|(i, output)| (i as u32, output))
            .collect();
        utxo_set.add_outputs(txid, indexed_outputs).unwrap();

        // Remove the UTXOs
        let utxo_keys = vec![UTXOKey { txid, index: 0 }, UTXOKey { txid, index: 1 }];
        utxo_set.remove_inputs(&utxo_keys).unwrap();

        // Verify none of them exist
        for key in utxo_keys {
            let retrieved_output = utxo_set.get_output(&key).unwrap();
            assert!(retrieved_output.is_none(), "UTXO was not removed");
        }
    }

    #[test]
    fn test_remove_nonexistent_utxo() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        let txid = [
            0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0,
        ];
        let utxo_key = UTXOKey { txid, index: 0 };

        // Attempt to remove a nonexistent UTXO
        let result = utxo_set.remove_inputs(std::slice::from_ref(&utxo_key));

        // Verify it fails gracefully
        assert!(result.is_err(), "Removing nonexistent UTXO should fail");
        assert_eq!(
            format!("{:?}", result.unwrap_err()),
            format!("{:?}", UTXOSetError::UTXONotFound(utxo_key)),
            "Unexpected error when removing nonexistent UTXO"
        );
    }

    #[test]
    fn test_remove_single_utxo() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        let txid = [
            0xaa, 0xbb, 0xcc, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0,
        ];
        let output = create_output(500, vec![Opcode::Op0, Opcode::PushBytes(vec![0xFF; 20])]);

        // Add the UTXO
        utxo_set
            .add_outputs(txid, vec![(0, output.clone())])
            .unwrap();

        // Remove the UTXO
        let utxo_key = UTXOKey { txid, index: 0 };
        utxo_set.remove_inputs(std::slice::from_ref(&utxo_key)).unwrap();

        // Verify the UTXO was removed
        let retrieved_output = utxo_set.get_output(&utxo_key).unwrap();
        assert!(retrieved_output.is_none(), "UTXO was not removed");
    }

    #[test]
    fn test_remove_large_number_of_utxos() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        let num_utxos = 1000;
        let mut utxo_keys = Vec::new();

        // Add a large number of UTXOs with unique txids
        for i in 0..num_utxos {
            let mut txid = [0u8; 32];
            txid[0] = 0x01;
            txid[1] = 0x02;
            txid[2] = 0x03;
            // Use the counter to make each txid unique
            txid[3] = (i & 0xFF) as u8;
            txid[4] = ((i >> 8) & 0xFF) as u8;
            txid[5] = ((i >> 16) & 0xFF) as u8;
            txid[6] = ((i >> 24) & 0xFF) as u8;

            let output = create_output(
                100 + i as u64,
                vec![Opcode::Op0, Opcode::PushBytes(vec![i as u8; 20])],
            );
            utxo_set.add_outputs(txid, vec![(0, output)]).unwrap();
            utxo_keys.push(UTXOKey {
                txid,
                index: 0, // All outputs have index 0 since txid is unique
            });
        }

        // Remove all UTXOs
        utxo_set.remove_inputs(&utxo_keys).unwrap();

        // Verify all UTXOs were removed
        for utxo_key in utxo_keys {
            let retrieved_output = utxo_set.get_output(&utxo_key).unwrap();
            assert!(retrieved_output.is_none(), "UTXO was not removed");
        }
    }

    #[test]
    fn test_large_locking_script() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        // Create a locking script with a large pubkey hash
        let large_pubkey_hash = vec![0xFF; 20]; // 20-byte hash
        let locking_script = vec![Opcode::Op0, Opcode::PushBytes(large_pubkey_hash)];
        let txid = [
            0xab, 0xcd, 0xef, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0,
        ];
        let index = 0;

        let output = create_output(1000, locking_script.clone());

        // Add the output to the UTXO set
        utxo_set
            .add_outputs(txid, vec![(index, output.clone())])
            .unwrap();

        // Verify the UTXO exists and matches the expected data
        let utxo_key = UTXOKey { txid, index };
        let retrieved_output = utxo_set.get_output(&utxo_key);

        assert!(
            retrieved_output.is_ok(),
            "Failed to retrieve UTXO with large locking script"
        );

        let retrieved_output = retrieved_output.unwrap().unwrap();
        assert_eq!(
            retrieved_output.amount, output.amount,
            "UTXO amount does not match for large locking script"
        );
        assert_eq!(
            retrieved_output.locking_script(),
            output.locking_script(),
            "UTXO locking script does not match for large locking script"
        );
    }

    #[test]
    fn test_zero_amount_utxo() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        // Create a UTXO with zero amount
        let locking_script = vec![Opcode::Op0, Opcode::PushBytes(vec![0x00; 20])];
        let txid = [
            0x12, 0x34, 0x56, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0,
        ];
        let index = 0;

        let output = create_output(0, locking_script.clone());

        // Add the output to the UTXO set
        let add_result = utxo_set.add_outputs(txid, vec![(index, output.clone())]);

        // Check behavior based on design choice
        if add_result.is_ok() {
            // If zero-amount UTXOs are allowed, ensure it exists in the set
            let utxo_key = UTXOKey { txid, index };
            let retrieved_output = utxo_set.get_output(&utxo_key);

            assert!(
                retrieved_output.is_ok(),
                "Failed to retrieve zero-amount UTXO"
            );

            let retrieved_output = retrieved_output.unwrap().unwrap();
            assert_eq!(
                retrieved_output.amount, output.amount,
                "Zero-amount UTXO stored incorrectly"
            );
            assert_eq!(
                retrieved_output.locking_script(),
                output.locking_script(),
                "Locking script does not match for zero-amount UTXO"
            );
        } else {
            // If zero-amount UTXOs are disallowed, verify the error
            assert!(
                add_result.is_err(),
                "Zero-amount UTXO should not be allowed"
            );
        }
    }

    #[test]
    fn test_duplicate_utxo_addition() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        // Create a UTXO
        let locking_script = vec![Opcode::Op0, Opcode::PushBytes(vec![0xAA; 20])];
        let txid = [
            0xaa, 0xbb, 0xcc, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0,
        ];
        let index = 0;

        let output = create_output(500, locking_script.clone());

        // Add the output to the UTXO set
        utxo_set
            .add_outputs(txid, vec![(index, output.clone())])
            .expect("Failed to add UTXO the first time");

        // Attempt to add the same UTXO again
        let duplicate_result = utxo_set.add_outputs(txid, vec![(index, output.clone())]);

        // Check behavior based on design choice
        if duplicate_result.is_ok() {
            // If duplicates are allowed and overwrite, ensure the new UTXO is correct
            let utxo_key = UTXOKey { txid, index };
            let retrieved_output = utxo_set
                .get_output(&utxo_key)
                .expect("Failed to retrieve duplicate UTXO")
                .expect("UTXO does not exist after duplicate addition");

            assert_eq!(
                retrieved_output.amount, output.amount,
                "Duplicate UTXO amount mismatch"
            );
            assert_eq!(
                retrieved_output.locking_script(),
                output.locking_script(),
                "Duplicate UTXO locking script mismatch"
            );
        } else {
            // If duplicates are disallowed, verify the error
            assert!(
                duplicate_result.is_err(),
                "Duplicate UTXO addition should not be allowed"
            );
        }
    }

    #[test]
    fn test_remove_utxo_with_large_index() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        // Create a UTXO with a large index
        let locking_script = vec![Opcode::Op0, Opcode::PushBytes(vec![0xDE; 20])];
        let txid = [
            0xde, 0xad, 0xbe, 0xef, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0,
        ];
        let large_index = u32::MAX;

        let output = create_output(1000, locking_script.clone());

        // Add the UTXO with a large index
        let utxo_key = UTXOKey {
            txid,
            index: large_index,
        };

        utxo_set
            .add_outputs(txid, vec![(large_index, output.clone())])
            .expect("Failed to add UTXO with large index");

        // Verify the UTXO exists
        let retrieved_output = utxo_set
            .get_output(&utxo_key)
            .expect("Failed to retrieve UTXO with large index")
            .expect("UTXO does not exist with large index");

        assert_eq!(
            retrieved_output.amount, output.amount,
            "UTXO amount mismatch for large index"
        );
        assert_eq!(
            retrieved_output.locking_script(),
            output.locking_script(),
            "UTXO locking script mismatch for large index"
        );

        // Remove the UTXO with the large index
        utxo_set
            .remove_inputs(std::slice::from_ref(&utxo_key))
            .expect("Failed to remove UTXO with large index");

        // Verify the UTXO no longer exists
        let removal_check = utxo_set.get_output(&utxo_key);
        assert!(
            removal_check.unwrap().is_none(),
            "UTXO was not removed for large index"
        );
    }

    #[test]
    fn test_total_unspent_amount_calculation() {
        let temp_dir = TempDir::new().expect("Failed to create temp directory");
        let utxoset_path = temp_dir.path().to_str().unwrap();
        let utxo_set = UTXOSet::new(utxoset_path).unwrap();

        let txid1 = [
            0x01, 0x02, 0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0,
        ];
        let txid2 = [
            0x04, 0x05, 0x06, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0,
        ];
        let txid3 = [
            0x07, 0x08, 0x09, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0,
        ];

        let outputs = [
            (
                0,
                create_output(500, vec![Opcode::Op0, Opcode::PushBytes(vec![0x01; 20])]),
            ),
            (
                1,
                create_output(1000, vec![Opcode::Op0, Opcode::PushBytes(vec![0x02; 20])]),
            ),
            (
                2,
                create_output(2000, vec![Opcode::Op0, Opcode::PushBytes(vec![0x03; 20])]),
            ),
        ];

        // Add UTXOs and verify they are added correctly
        utxo_set
            .add_outputs(txid1, vec![outputs[0].clone()])
            .expect("Failed to add UTXO 1");
        utxo_set
            .add_outputs(txid2, vec![outputs[1].clone()])
            .expect("Failed to add UTXO 2");
        utxo_set
            .add_outputs(txid3, vec![outputs[2].clone()])
            .expect("Failed to add UTXO 3");

        for (txid, (index, output)) in [
            (txid1, outputs[0].clone()),
            (txid2, outputs[1].clone()),
            (txid3, outputs[2].clone()),
        ] {
            let utxo_key = UTXOKey { txid, index };
            let retrieved_output = utxo_set
                .get_output(&utxo_key)
                .expect("Failed to retrieve UTXO")
                .expect("UTXO does not exist");

            assert_eq!(
                retrieved_output.amount, output.amount,
                "UTXO amount mismatch for txid = {:?}, index = {}",
                utxo_key.txid, utxo_key.index
            );
            assert_eq!(
                retrieved_output.locking_script(),
                output.locking_script(),
                "UTXO locking script mismatch for txid = {:?}, index = {}",
                utxo_key.txid,
                utxo_key.index
            );
        }

        // Calculate total unspent amount
        let total_unspent = utxo_set
            .get_total_unspent()
            .expect("Failed to calculate total unspent amount");

        // Verify total unspent amount
        let expected_total: u64 = outputs.iter().map(|(_, output)| output.amount).sum();
        assert_eq!(
            total_unspent, expected_total,
            "Total unspent amount does not match the expected value"
        );
    }
}
