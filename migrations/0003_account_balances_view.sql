-- 0003_account_balances_view.sql (tiket #2)
-- Saldo akun adalah TURUNAN. Tidak ada kolom balance di chart_of_accounts
-- yang di-update manual (drift-prone); view ini yang jadi satu-satunya
-- sumber saldo untuk laporan dan domain.
--
-- Aturan:
--   * hanya jurnal berstatus posted yang dihitung (draft dan void tidak),
--   * semua akun tetap muncul walau belum punya baris (LEFT JOIN),
--   * `balance` = debit - kredit (bertanda, debit positif),
--   * `normal_balance_amount` = sisi normal akun (kontra akun aman).

CREATE VIEW v_account_balances AS
SELECT coa.code,
       coa.name,
       coa.type,
       coa.normal_balance,
       coa.is_active,
       COALESCE(agg.total_debit, 0)::NUMERIC(18, 2)  AS total_debit,
       COALESCE(agg.total_credit, 0)::NUMERIC(18, 2) AS total_credit,
       (COALESCE(agg.total_debit, 0) - COALESCE(agg.total_credit, 0))::NUMERIC(18, 2)
           AS balance,
       (CASE coa.normal_balance
            WHEN 'debit' THEN COALESCE(agg.total_debit, 0) - COALESCE(agg.total_credit, 0)
            ELSE COALESCE(agg.total_credit, 0) - COALESCE(agg.total_debit, 0)
        END)::NUMERIC(18, 2) AS normal_balance_amount
FROM chart_of_accounts coa
LEFT JOIN (
    SELECT l.account_code,
           sum(l.debit)  AS total_debit,
           sum(l.credit) AS total_credit
      FROM journal_lines l
      JOIN journal_entries e ON e.id = l.entry_id
     WHERE e.status = 'posted'
     GROUP BY l.account_code
) agg ON agg.account_code = coa.code;
