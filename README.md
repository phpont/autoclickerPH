# Autoclicker

Um autoclicker para Windows que ativa enquanto voce segura o botao esquerdo do mouse. Sem hotkeys, sem configuracao complicada - so segurar e clicar.

## Download

**[Baixar ultima versao](https://github.com/phpont/autoclickerPH/releases/latest)**

Clique no link acima e baixe o `autoclicker.exe`. Execute diretamente, nao precisa instalar nada.

## Funcionalidades

- Segure o botao esquerdo do mouse para auto-clicar
- CPS (cliques por segundo) ajustavel de 1 a 100
- Detecta apenas cliques fisicos, ignora os cliques simulados
- Interface minimalista e limpa

## Como Usar

1. Execute o `autoclicker.exe`
2. Ajuste o CPS desejado com o slider
3. Clique em "Enable"
4. Segure o botao esquerdo do mouse em qualquer lugar para auto-clicar
5. Solte para parar
6. Clique em "Disable" quando terminar

## Requisitos

- Windows 10/11

## Compilar do Codigo Fonte

Se preferir compilar voce mesmo:

```bash
git clone https://github.com/phpont/autoclickerPH.git
cd autoclickerPH
cargo build --release
```

Requer Rust 1.75+. O binario vai estar em `target/release/autoclicker.exe`.

## Como Funciona

O app instala um hook de mouse de baixo nivel no Windows para detectar quando voce pressiona/solta o botao esquerdo. Quando o clicker esta ativado e voce esta segurando o botao, ele simula cliques na taxa configurada.

O truque e distinguir seus cliques reais dos simulados. O Windows marca input injetado com uma flag especial (`LLMHF_INJECTED`), entao ignoramos eventos com essa flag. Isso evita o loop infinito de feedback que normalmente aconteceria.

## Limitacoes Conhecidas

- Apenas Windows (usa Win32 API diretamente)
- Alguns jogos com anti-cheat podem bloquear a injecao de input
- CPS muito alto (80+) pode nao ser perfeitamente consistente devido ao agendamento de threads

## Licenca

MIT
