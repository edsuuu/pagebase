# Política de segurança

## Como relatar

Não abra issue pública. Na aba **Security** do repositório, use **Report a vulnerability** ([relato privado do GitHub](https://github.com/edsuuu/jatoba-db/security/advisories/new)). Descreva como reproduzir e o que a falha permite.

O projeto é mantido em tempo livre e não promete prazo. O relato é respondido na própria conversa privada, e a correção é publicada antes dos detalhes.

## O que interessa

- Commit confirmado que se perde, ou transação que aparece pela metade.
- Entrada de cliente ou arquivo adulterado que derruba o processo, estoura memória sem limite ou lê fora do banco.
- Resposta errada a uma consulta aceita.
- Acesso à porta a partir de outra máquina.

## O que já é conhecido

Não há senha nem TLS: o servidor só escuta em loopback e **qualquer processo local lê e escreve o banco**. Os demais limites estão no [README](README.md#limites-conhecidos). O jatoba-db não é para produção.

## Versões

Só a `main` recebe correção até a 1.0.
