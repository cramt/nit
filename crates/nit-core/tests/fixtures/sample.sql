-- Invoices and what is read from them.
CREATE TYPE "invoiceStatus" AS ENUM ('Draft', 'Paid');

CREATE TABLE "invoice" (
  "id" TEXT NOT NULL DEFAULT id('inv'),
  "companyId" TEXT NOT NULL,
  "status" "invoiceStatus" NOT NULL DEFAULT 'Draft',
  CONSTRAINT "invoice_pkey" PRIMARY KEY ("id", "companyId")
);

CREATE INDEX "invoice_companyId_idx" ON "invoice" ("companyId");

CREATE OR REPLACE VIEW "invoices" AS
  SELECT * FROM "invoice" WHERE "status" = 'Paid';

CREATE POLICY "Employees can read invoices" ON "public"."invoice"
  FOR SELECT USING (has_account_permission('billing_reader', "companyId"));

CREATE OR REPLACE FUNCTION get_invoice_total(invoice_id TEXT)
RETURNS NUMERIC
LANGUAGE plpgsql
AS $$
BEGIN
  RETURN (SELECT count(*) FROM "invoice" WHERE "id" = invoice_id);
END;
$$;

CREATE TRIGGER "invoice_audit"
  AFTER INSERT ON "invoice"
  FOR EACH ROW EXECUTE FUNCTION get_invoice_total();

ALTER TABLE "invoice" ADD COLUMN "total" NUMERIC;
