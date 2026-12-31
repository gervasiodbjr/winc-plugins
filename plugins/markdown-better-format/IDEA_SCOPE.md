# Markdown Better Format: escopo da v1

Aprovado em 2026-12-30.

## Objetivo

Ler e editar arquivos `.md` no Winc com uma experiência próxima à do Obsidian: documento
formatado e compacto, editado bloco a bloco, sem perder alterações não salvas.

**Público:** uso pessoal, com instalação local no macOS. Interface em português e inglês.

## Decisões

1. **Abertura:** o `.md` abre na página do plugin. "Abrir com" volta ao editor de texto.
2. **Edição por bloco:**
   - um clique abre o bloco como Markdown puro; clicar em um link abre o link;
   - o texto entra no documento enquanto se digita;
   - Esc ou clicar fora volta ao formatado;
   - uma linha em branco no fim do bloco cria o próximo;
   - um botão "+" no fim adiciona um bloco, inclusive em arquivo vazio.
3. **Modos da página:** botões próprios "Formatado" e "Dividido".
4. **Salvamento:** Cmd+S, indicação de alterações não salvas e aviso ao fechar.
5. **Linhas em branco:** ocultas só na tela. O arquivo não é alterado.
6. **Botões Split e Preview do Winc:** mesmo visual, com tarefas e links clicáveis, sem edição
   por bloco. O plugin é escolhido uma vez no menu de visualização.
7. **Sintaxe:** Markdown comum, tarefas `- [ ]` clicáveis, imagens locais, propriedades (`---`),
   `[[nota]]`, callouts `> [!note]`, `==realce==` e `![[foto.png]]`.

## Fora da v1

Notas embutidas, lista de notas que apontam para a atual, tags clicáveis, autocompletar de `[[`
e publicação no catálogo.

## Suposições aceitas

- O visual segue as cores e fontes do tema do Winc.
- Trechos não editados são salvos exatamente como estavam.
- Se outro programa alterar o arquivo e houver alterações não salvas, o plugin avisa e deixa
  escolher. Nunca sobrescreve em silêncio.
- `[[nota]]` inexistente mostra um aviso e não cria o arquivo.
- Acima de 100.000 caracteres, "Dividido" não permite editar o texto.

## Limites do Winc que motivaram o desenho

Levantados no schema oficial (protocolo 1, revisão 45) e no código do Winc (`e2c7717`).
Ainda não testados no app instalado (0.4.0), que pode ter uma revisão anterior.

- Não há componente de texto formatado editável. O `canvas` não recebe teclas com Cmd, Ctrl ou Alt.
- Abas de página do plugin (`opens`) não mostram os botões Split e Preview.
- `winc/applyEdit` aceita uma alteração por interação, em até 30 segundos. `winc/input` e a tecla
  Escape não contam como interação. Por isso a edição contínua fica na página própria.
- `winc/setDirty` só vale para páginas de arquivo, não para páginas `where: preview`.
- Em Markdown, a visualização interna é a inicial. A escolha do plugin é lembrada por extensão,
  mas uma visualização padrão de Markdown fixada nas configurações prevalece sobre o modo lembrado.
- Um `input` aceita até 10.000 caracteres, e há até 64 por página.
- Um `code` editável aceita até 100.000 caracteres e cresce até 30 linhas antes de rolar por dentro.
- O componente `markdown` não carrega imagens externas. O plugin precisa enviá-las com `winc/putImage`.

## Riscos

| Risco | Como tratar |
| --- | --- |
| A edição por bloco incomodar no uso diário | Testar antes com células Markdown do plugin ipynb Notebook, por 30 minutos |
| Alterar trechos não editados ao salvar | Testes que comparam o arquivo byte a byte |
| Arquivo alterado por fora durante a edição | Aviso de conflito com escolha do usuário |
| Bloco acima de 10.000 caracteres | Abrir o arquivo no editor de texto |
