# The blockchain-rs virtual machine

A lightweight, stack-based scripting engine for blockchain transactions, inspired by Bitcoin Script. The scripting engine is designed to validate transaction conditions, enabling programmable behavior for inputs and outputs in a secure, decentralized manner.

## Features

- **Stack-Based Execution**: Operations are performed on a stack with a Last-In-First-Out (LIFO) structure.
- **Cryptographic Verification**: Includes signature verification over a generic signature implementing the `Signature` trait.
- **Modular Context**: The engine allows integration with transaction hash computation and blockchain validation.

## How It Works

The scripting engine executes a sequence of instructions (opcodes) provided as a script. These scripts are used to define the conditions under which a transaction output can be spent (locking scripts) and how those conditions are fulfilled (unlocking scripts).

The engine operates on two main components:
1. **Stack**: A data structure where opcodes operate.
2. **Context**: External data (e.g., transaction hash) provided during execution.

---

## Available Opcodes

| Opcode            | Description                                                                                           |
| ----------------- | ----------------------------------------------------------------------------------------------------- |
| `PushBytes(data)` | Pushes the provided byte array onto the stack.                                                        |
| `OpDup`           | Duplicates the top item on the stack.                                                                 |
| `OpHash160`       | Replaces the top item with its Keccak-160 hash (SHA-3 based).                                         |
| `OpEqualVerify`   | Pops the top two items, checks their equality, and fails if they are not equal.                       |
| `OpCheckSig`      | Pops a public key and signature from the stack and verifies the signature using the transaction hash. |

---

## Example Scripts

### 1. Pay-to-Public-Key-Hash (P2PKH)

A standard P2PKH script ensures that only the owner of a specific public key can spend the funds. The locking script (output) and unlocking script (input) are shown below.

#### Locking Script (Output)
```<OpDup> <OpHash160> <PublicKeyHash> <OpEqualVerify> <OpCheckSig>```


#### Unlocking Script (Input)
```<Signature> <PublicKey>```


#### Execution Steps
1. Push `<Signature>` and `<PublicKey>` from the unlocking script.
2. Duplicate the public key (`OpDup`).
3. Hash the duplicate with `OpHash160`.
4. Push the `<PublicKeyHash>` from the locking script.
5. Compare the hash and `<PublicKeyHash>` with `OpEqualVerify`.
6. Verify the signature against the public key and transaction hash with `OpCheckSig`.

---

## Example Usage

Here’s an example script that validates a signature:

```rust
let script = vec![
    Opcode::PushBytes(signature_bytes),
    Opcode::PushBytes(public_key_bytes),
    Opcode::OpCheckSig,
];

let context = ScriptContext {
    tx_hash: compute_transaction_hash(&serialized_tx),
};

let mut interpreter = ScriptInterpreter::new();
let result = interpreter.execute::<TestSignature>(script, &context);

assert!(result.is_ok());
assert_eq!(interpreter.stack, vec![vec![1]]); // Stack contains `1` on success