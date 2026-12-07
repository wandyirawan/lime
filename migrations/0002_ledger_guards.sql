-- 0002_ledger_guards.sql (tiket #2)
-- Invariant buku besar dijaga PostgreSQL, bukan hanya kode aplikasi — tetap
-- berlaku walau ada yang menulis langsung lewat psql:
--   1. Σdebit = Σkredit per jurnal, minimal 2 baris (double-entry). Dicek
--      deferred constraint trigger saat COMMIT — bukan validasi per statement.
--   2. Jurnal posted append-only: satu-satunya UPDATE yang sah adalah
--      posted -> void (isi void_reason); DELETE ditolak.
--   3. Baris jurnal hanya boleh ditulis/diubah/dihapus selagi draft.
--   4. Posting ke periode closed ditolak.
--
-- Kode error (SQLSTATE) untuk test/domain:
--   LM001 = jurnal tidak balance / kurang dari 2 baris
--   LM002 = pelanggaran append-only / transisi status tidak sah
--   LM003 = posting ke periode closed

-- ---------------------------------------------------------------------------
-- 1. Balance invariant (deferred) — dicek saat commit.
-- ---------------------------------------------------------------------------
CREATE FUNCTION ledger_assert_balanced_fn()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    v_entry_id UUID;
    v_status   TEXT;
    v_lines    INTEGER;
    v_debit    NUMERIC(18, 2);
    v_credit   NUMERIC(18, 2);
BEGIN
    IF TG_TABLE_NAME = 'journal_lines' THEN
        v_entry_id := COALESCE(NEW.entry_id, OLD.entry_id);
    ELSE
        v_entry_id := NEW.id;
    END IF;

    SELECT status INTO v_status FROM journal_entries WHERE id = v_entry_id;
    -- Jurnal void = arsip beku; tidak perlu dicek ulang.
    IF v_status IS NULL OR v_status = 'void' THEN
        RETURN NULL;
    END IF;

    SELECT count(*), COALESCE(sum(debit), 0), COALESCE(sum(credit), 0)
      INTO v_lines, v_debit, v_credit
      FROM journal_lines
     WHERE entry_id = v_entry_id;

    IF v_lines < 2 THEN
        RAISE EXCEPTION 'jurnal % wajib minimal 2 baris (double-entry), ada %',
            v_entry_id, v_lines
            USING ERRCODE = 'LM001';
    END IF;
    IF v_debit <> v_credit THEN
        RAISE EXCEPTION 'jurnal % tidak balance: debit % <> kredit %',
            v_entry_id, v_debit, v_credit
            USING ERRCODE = 'LM001';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER trg_journal_entries_balanced
AFTER INSERT OR UPDATE ON journal_entries
DEFERRABLE INITIALLY DEFERRED
FOR EACH ROW EXECUTE FUNCTION ledger_assert_balanced_fn();

CREATE CONSTRAINT TRIGGER trg_journal_lines_balanced
AFTER INSERT OR UPDATE OR DELETE ON journal_lines
DEFERRABLE INITIALLY DEFERRED
FOR EACH ROW EXECUTE FUNCTION ledger_assert_balanced_fn();

-- ---------------------------------------------------------------------------
-- 2. Siklus hidup jurnal + append-only.
-- ---------------------------------------------------------------------------
CREATE FUNCTION journal_entries_guard_fn()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        IF OLD.status <> 'draft' THEN
            RAISE EXCEPTION 'jurnal % berstatus % — append-only: hanya draft yang boleh dihapus',
                OLD.jv_number, OLD.status
                USING ERRCODE = 'LM002';
        END IF;
        RETURN OLD;
    END IF;

    IF TG_OP = 'INSERT' THEN
        -- Jurnal selalu lahir draft: baris diisi dulu, baru diposting.
        IF NEW.status <> 'draft' THEN
            RAISE EXCEPTION 'jurnal baru wajib berstatus draft (dapat %)', NEW.status
                USING ERRCODE = 'LM002';
        END IF;
        NEW.posted_at := NULL;
        NEW.voided_at := NULL;
        NEW.void_reason := NULL;
        RETURN NEW;
    END IF;

    -- UPDATE
    IF OLD.status = 'draft' THEN
        IF NEW.status = 'posted' THEN
            NEW.posted_at := COALESCE(NEW.posted_at, now());
            NEW.voided_at := NULL;
            NEW.void_reason := NULL;
        ELSIF NEW.status = 'draft' THEN
            NEW.posted_at := NULL;
            NEW.voided_at := NULL;
            NEW.void_reason := NULL;
        ELSE
            RAISE EXCEPTION 'transisi jurnal % draft -> % tidak sah (draft hanya boleh diposting atau dihapus)',
                OLD.jv_number, NEW.status
                USING ERRCODE = 'LM002';
        END IF;
        RETURN NEW;
    END IF;

    IF OLD.status = 'posted' THEN
        IF NEW.status = 'draft' THEN
            RAISE EXCEPTION 'jurnal % tidak boleh kembali ke draft', OLD.jv_number
                USING ERRCODE = 'LM002';
        ELSIF NEW.status <> 'void' THEN
            RAISE EXCEPTION 'jurnal % sudah posted — koreksi lewat void + jurnal baru',
                OLD.jv_number
                USING ERRCODE = 'LM002';
        END IF;

        -- Void hanya menandai; isi jurnal tidak boleh berubah.
        IF NEW.id IS DISTINCT FROM OLD.id
           OR NEW.jv_number IS DISTINCT FROM OLD.jv_number
           OR NEW.entry_date IS DISTINCT FROM OLD.entry_date
           OR NEW.source_type IS DISTINCT FROM OLD.source_type
           OR NEW.source_id IS DISTINCT FROM OLD.source_id
           OR NEW.description IS DISTINCT FROM OLD.description
           OR NEW.created_at IS DISTINCT FROM OLD.created_at
           OR NEW.posted_at IS DISTINCT FROM OLD.posted_at THEN
            RAISE EXCEPTION 'void jurnal % hanya boleh mengisi voided_at/void_reason',
                OLD.jv_number
                USING ERRCODE = 'LM002';
        END IF;
        IF btrim(COALESCE(NEW.void_reason, '')) = '' THEN
            RAISE EXCEPTION 'void jurnal % wajib punya void_reason', OLD.jv_number
                USING ERRCODE = 'LM002';
        END IF;
        -- Waktu void selalu waktu server, bukan kiriman klien.
        NEW.voided_at := now();
        RETURN NEW;
    END IF;

    -- OLD.status = 'void' = arsip beku.
    RAISE EXCEPTION 'jurnal % sudah void — tidak boleh diubah', OLD.jv_number
        USING ERRCODE = 'LM002';
END;
$$;

CREATE TRIGGER trg_journal_entries_guard
BEFORE INSERT OR UPDATE OR DELETE ON journal_entries
FOR EACH ROW EXECUTE FUNCTION journal_entries_guard_fn();

-- ---------------------------------------------------------------------------
-- 3. Baris hanya boleh ditulis selagi draft (append-only setelah posted).
-- ---------------------------------------------------------------------------
CREATE FUNCTION journal_lines_guard_fn()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    v_old_status TEXT;
    v_new_status TEXT;
BEGIN
    -- Baris milik satu jurnal; memindahkan baris antar jurnal akan membuat
    -- jurnal asal tidak dicek ulang oleh balance trigger. Larang total.
    IF TG_OP = 'UPDATE' AND NEW.entry_id IS DISTINCT FROM OLD.entry_id THEN
        RAISE EXCEPTION 'baris jurnal tidak boleh dipindah antar jurnal (% -> %)',
            OLD.entry_id, NEW.entry_id
            USING ERRCODE = 'LM002';
    END IF;

    IF TG_OP IN ('UPDATE', 'DELETE') THEN
        SELECT status INTO v_old_status FROM journal_entries WHERE id = OLD.entry_id;
        IF v_old_status IS NOT NULL AND v_old_status <> 'draft' THEN
            RAISE EXCEPTION 'baris jurnal % berstatus % — hanya draft yang boleh diubah',
                OLD.entry_id, v_old_status
                USING ERRCODE = 'LM002';
        END IF;
    END IF;

    IF TG_OP IN ('INSERT', 'UPDATE') THEN
        SELECT status INTO v_new_status FROM journal_entries WHERE id = NEW.entry_id;
        IF v_new_status IS DISTINCT FROM 'draft' THEN
            RAISE EXCEPTION 'baris hanya boleh ditulis saat jurnal draft (jurnal % berstatus %)',
                NEW.entry_id, COALESCE(v_new_status, 'hilang')
                USING ERRCODE = 'LM002';
        END IF;
    END IF;

    RETURN COALESCE(NEW, OLD);
END;
$$;

CREATE TRIGGER trg_journal_lines_guard
BEFORE INSERT OR UPDATE OR DELETE ON journal_lines
FOR EACH ROW EXECUTE FUNCTION journal_lines_guard_fn();

-- ---------------------------------------------------------------------------
-- 4. Period gate — posting ke periode closed ditolak.
-- ---------------------------------------------------------------------------
CREATE FUNCTION journal_entries_period_gate_fn()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    v_year   INTEGER := EXTRACT(YEAR FROM NEW.entry_date)::INTEGER;
    v_month  INTEGER := EXTRACT(MONTH FROM NEW.entry_date)::INTEGER;
    v_status TEXT;
BEGIN
    -- Gate hanya saat posting, bukan saat draft dibentuk/diubah.
    IF NEW.status <> 'posted' THEN
        RETURN NEW;
    END IF;
    IF TG_OP = 'UPDATE' AND OLD.status = 'posted' THEN
        RETURN NEW;
    END IF;

    SELECT status INTO v_status
      FROM accounting_periods
     WHERE year = v_year AND month = v_month;

    -- Tidak ada baris periode = open.
    IF v_status = 'closed' THEN
        RAISE EXCEPTION 'periode %-% closed — jurnal % tidak boleh diposting',
            v_year, v_month, NEW.jv_number
            USING ERRCODE = 'LM003';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER trg_journal_entries_period_gate
BEFORE INSERT OR UPDATE ON journal_entries
FOR EACH ROW EXECUTE FUNCTION journal_entries_period_gate_fn();
