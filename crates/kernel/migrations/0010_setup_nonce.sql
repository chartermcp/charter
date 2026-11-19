-- One row. The setup secret's hash, and when a successful /setup burned it.
CREATE TABLE IF NOT EXISTS metadata_setup_nonce (
    id          boolean PRIMARY KEY DEFAULT true CHECK (id),
    token_hash  text NOT NULL,
    consumed_at timestamptz
);
