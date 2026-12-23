CREATE TABLE cliente (id INTEGER PRIMARY KEY, nome TEXT NOT NULL, cidade TEXT);
INSERT INTO cliente VALUES (1, 'Ana', 'Recife'), (2, 'Bia', NULL),
  (3, 'Caio', 'Belém');
SELECT nome, cidade FROM cliente WHERE id >= 2 ORDER BY nome;
BEGIN;
DELETE FROM cliente;
ROLLBACK;
SELECT COUNT(*) FROM cliente;
sair
