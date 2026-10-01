## pt-BR reference catalog — the complete Brazilian Portuguese translation
## (docs/reference/translations.md: "pt-BR (the reference translation)").
## Shipped catalog #2, registered by i18n task 11 (specs/i18n/tasks.md)
## alongside the English baseline in
## crates/ui/src/i18n/catalog.rs::shipped_catalogs(). Every key below
## mirrors resources/i18n/en.ftl's own key set exactly (stability rule,
## docs/reference/translations.md: "once a key ships in the English
## baseline, its meaning is fixed") — no key renames, no keys added that
## English does not also define. Comments stay in English
## (docs/standards/logging-errors.md's English-only rule, applied here to
## source comments generally, not just log output); only the message
## values themselves are Portuguese.

catalog-language-name = Português (Brasil)

## error-* — mirrors en.ftl's error mapper namespace.

error-empty-name = O nome da conexão não pode estar vazio.
error-empty-host = O host não pode estar vazio.
error-invalid-port = A porta deve estar entre 1 e 65535.
error-empty-database = O nome do banco de dados não pode estar vazio.
error-empty-user = O nome de usuário não pode estar vazio.
error-duplicate-name = Já existe uma definição de conexão com este nome.
error-definition-not-found = Não existe nenhuma definição de conexão para este item.
error-duplicate-id = Mais de uma definição de conexão reivindica a mesma identidade.
error-network-unreachable = Não foi possível alcançar o servidor.
error-auth-failed = Falha na autenticação.
error-tls-failed = Falha na negociação TLS ou na validação do certificado.
error-unsupported-version = A versão do PostgreSQL do servidor não é compatível.
error-secret-store-unavailable = Nenhum armazenamento seguro persistente está disponível.
error-secret-store-access-denied = O acesso ao armazenamento seguro foi negado.
error-definitions-load-failed = Falha ao carregar as definições de conexão.
error-definitions-save-failed = Falha ao salvar as definições de conexão.
error-session-already-connected = Já existe uma sessão conectada para esta definição.
error-session-not-connected = Nenhuma sessão está conectada para esta definição.
error-import-connection-lost = A importação foi abortada: a conexão foi perdida, ou um privilégio necessário foi revogado durante a importação.
error-project-no-working-project = Não há projeto para salvar.
error-project-inspect-target = Não foi possível inspecionar o destino do salvamento: { $detail }
error-project-unsafe-schema-name = Um nome de schema não é seguro para usar como nome de arquivo: { $detail }
error-project-write-create-dir = Não foi possível criar o diretório do projeto: { $detail }
error-project-write-temp = Não foi possível escrever um arquivo do projeto: { $detail }
error-project-write-fsync = Não foi possível gravar um arquivo do projeto no disco: { $detail }
error-project-write-rename = Não foi possível confirmar um arquivo do projeto: { $detail }
error-project-load-read = Não foi possível ler o diretório do projeto: { $detail }
error-project-load-validate = Um arquivo do projeto falhou na validação: { $detail }
error-project-load-semantic = O projeto está internamente inconsistente: { $detail }
error-project-recent-update-failed = Não foi possível atualizar a lista de projetos recentes: { $detail }
error-project-missing-directory = Esse diretório de projeto está ausente ou não é um diretório: { $detail }

## { $code } is interpolated by the caller — see en.ftl's own note.
error-generic = Ocorreu um erro inesperado (código: { $code }).

## settings-* — mirrors en.ftl's settings dialog namespace.

settings-dialog-title = Configurações
settings-language-picker-label = Idioma
settings-language-system-option = Sistema
settings-language-stale-override-notice = O idioma salvo não está mais disponível. Usando o idioma do sistema.

## app-* — top-level app chrome.

app-window-title = pg-schema
app-window-title-dirty = pg-schema *
app-settings-button = Configurações

## connection-* — the connection-management surfaces.

connection-keyring-degraded-notice = Nenhum armazenamento seguro persistente está disponível. As senhas serão mantidas apenas durante esta sessão.
connection-list-new-button = Nova conexão

connection-editor-title-new = Nova conexão
connection-editor-title-edit = Editar conexão
connection-editor-name-label = Nome
connection-editor-name-hint = O nome não pode estar vazio.
connection-editor-host-label = Host
connection-editor-host-hint = O host não pode estar vazio.
connection-editor-port-label = Porta
connection-editor-database-label = Banco de dados
connection-editor-database-hint = O banco de dados não pode estar vazio.
connection-editor-user-label = Usuário
connection-editor-user-hint = O usuário não pode estar vazio.
connection-editor-password-label-new = Senha
connection-editor-password-label-edit = Senha (deixe em branco para manter a atual)
connection-editor-tls-label = Modo TLS
connection-editor-tls-option-disable = Desativar
connection-editor-tls-option-require = Exigir
connection-editor-tls-option-verify-full = Verificar totalmente
connection-editor-add-button = Adicionar
connection-editor-save-button = Salvar
connection-editor-duplicate-button = Duplicar
connection-editor-delete-button = Excluir
connection-editor-test-button = Testar conexão
connection-editor-cancel-test-button = Cancelar teste
connection-editor-connect-button = Conectar
connection-editor-cancel-connect-button = Cancelar conexão
connection-editor-disconnect-button = Desconectar
connection-editor-connected-label = Conectado.
connection-editor-test-succeeded = Conexão bem-sucedida — versão do servidor { $serverVersion }.
connection-editor-session-already-open = Já existe uma sessão aberta para esta conexão.
connection-editor-session-dropped-notice = A conexão foi encerrada inesperadamente.

connection-password-dialog-title = Senha necessária
connection-password-dialog-message = Nenhuma senha armazenada foi encontrada para esta conexão. Informe uma para continuar.
connection-password-dialog-placeholder = Senha
connection-password-dialog-save-checkbox = Salvar esta senha no chaveiro

connection-duplicate-dialog-title = Duplicar conexão
connection-duplicate-dialog-placeholder = Nome da nova conexão

## undo-* — mirrors en.ftl's Edit-menu Undo/Redo namespace.

undo-menu-undo-label = Desfazer
undo-menu-redo-label = Refazer

## workspace-* — mirrors en.ftl's workspace shell namespace.

workspace-menu-project = Projeto
workspace-menu-project-open = Abrir…
workspace-menu-project-recent = Projetos recentes
workspace-menu-project-recent-empty = Nenhum projeto recente
workspace-menu-project-save = Salvar
workspace-menu-project-save-as = Salvar como…
workspace-menu-project-close = Fechar projeto
workspace-menu-project-quit = Sair
workspace-menu-edit = Editar
workspace-menu-database = Banco de dados
workspace-menu-database-connections = Conexões…
workspace-menu-database-import = Importar…

workspace-connections-dialog-title = Conexões
workspace-import-dialog-title = Importar um banco de dados

workspace-empty-state-guidance = Nenhum projeto está aberto ainda. Gerencie suas conexões de banco de dados, importe um banco de dados para fazer engenharia reversa, ou abra um projeto existente para começar.
workspace-empty-state-manage-connections-button = Gerenciar conexões
workspace-empty-state-import-button = Importar um banco de dados
workspace-empty-state-open-project-button = Abrir um projeto
workspace-empty-state-recent-heading = Projetos recentes
workspace-empty-state-recent-missing = Ausente

project-open-dialog-title = Abrir projeto
project-save-as-dialog-title = Salvar projeto como
project-save-as-confirm-title = Substituir arquivos existentes?
project-save-as-confirm-message = O diretório selecionado não está vazio. O salvamento gravará arquivos do projeto nele. Continuar?
project-close-prompt-title = Alterações não salvas
project-close-prompt-message = Este projeto tem alterações não salvas. Salvar antes de fechar?
project-error-dialog-title = Erro do projeto
project-recent-missing-title = Projeto não encontrado
project-recent-missing-message = Este diretório de projeto está ausente ou foi movido. Removê-lo da lista de recentes?
project-recents-recovery-title = Projetos recentes
project-recents-recovery-message = A lista de projetos recentes não pôde ser lida e foi redefinida.

## import-wizard-* — mirrors en.ftl's import wizard content namespace.

import-wizard-step-connection-guidance = Escolha um banco de dados ao qual você está atualmente conectado e continue.
import-wizard-no-connections = Nenhuma conexão salva está conectada no momento. Abra Conexões e conecte-se a uma primeiro.
import-wizard-open-connections-button = Abrir Conexões…
import-wizard-next-button = Próximo
import-wizard-close-button = Fechar

import-wizard-discovering = Listando esquemas…
import-wizard-blocked-message = Nenhum esquema está visível com os privilégios desta conexão. A importação não pode continuar.
import-wizard-cancel-button = Cancelar
import-wizard-start-button = Iniciar importação

import-wizard-step-progress-title = Importando…
import-wizard-preparing = Preparando…

import-wizard-succeeded = Importação concluída: { $schemaCount ->
    [one] 1 esquema importado.
   *[other] { $schemaCount } esquemas importados.
}
import-wizard-external-notices = { $noticeCount ->
    [one] 1 referência aponta para fora dos esquemas importados (informativo).
   *[other] { $noticeCount } referências apontam para fora dos esquemas importados (informativo).
}
import-wizard-warnings = { $warningCount ->
    [one] 1 objeto foi ignorado devido a uma leitura degradada do catálogo.
   *[other] { $warningCount } objetos foram ignorados devido a uma leitura degradada do catálogo.
}
import-wizard-cancelled = Importação cancelada. Nenhuma alteração foi feita.
import-wizard-new-import-button = Nova importação

import-wizard-phase-sequences = Sequências
import-wizard-phase-enum-types = Tipos enumerados
import-wizard-phase-domain-types = Tipos de domínio
import-wizard-phase-composite-types = Tipos compostos
import-wizard-phase-tables = Tabelas
import-wizard-phase-views = Visões
import-wizard-phase-materialized-views = Visões materializadas
import-wizard-phase-functions = Funções
import-wizard-phase-procedures = Procedimentos

## workspace-tree-* / workspace-schema-tab-* — mirrors en.ftl's loaded
## workspace content namespace.

workspace-tree-group-sequences = Sequências
workspace-tree-group-enum-types = Tipos enumerados
workspace-tree-group-domain-types = Tipos de domínio
workspace-tree-group-composite-types = Tipos compostos
workspace-tree-group-tables = Tabelas
workspace-tree-group-views = Visões
workspace-tree-group-materialized-views = Visões materializadas
workspace-tree-group-functions = Funções
workspace-tree-group-procedures = Procedimentos

## diagram-layout-* — mirrors en.ftl's DiagramCanvas.qml layout-mode toggle,
## reset command, undo control, and confirmation dialog
## (specs/diagram-layout/tasks.md task 22).

diagram-layout-mode-preserve-label = Preservar meu layout
diagram-layout-mode-automatic-label = Aceitar alterações automáticas
diagram-layout-reset-button = Redefinir layout
diagram-layout-reset-confirm-title = Redefinir o layout?
diagram-layout-reset-confirm-message = Isso substitui seu arranjo atual por um layout automático novo. Suas tabelas posicionadas manualmente deixarão de ser marcadas como posicionadas manualmente. Você pode desfazer isso depois.

## edit-field-* / error-edit-* / warning-edit-* — mirrors en.ftl's
## model-editing shared field components and DiagnosticKind mapper keys
## (specs/model-editing/tasks.md task 17).

edit-field-name-label = Nome
edit-field-data-type-label = Tipo de dados
edit-field-column-label = Coluna
edit-field-sql-body-label = Corpo SQL
edit-field-comment-label = Comentário
edit-field-unlogged-label = Unlogged
edit-field-collation-label = Collation
edit-field-not-null-label = Não nulo
edit-field-generation-label = Default / identity / generated
edit-generation-none = Nenhum
edit-generation-default = Expressão default
edit-generation-identity = Identity
edit-generation-generated = Generated
edit-field-default-expression-label = Expressão default
edit-field-identity-generation-label = Geração identity
edit-identity-always = Always
edit-identity-by-default = By default
edit-field-generated-expression-label = Expressão generated
edit-field-identity-sequence-heading = Sequência identity
edit-field-identity-sequence-data-type-label = Tipo da sequência
edit-field-identity-sequence-unlogged-label = Sequência unlogged
edit-field-identity-sequence-start-label = Valor inicial
edit-field-identity-sequence-increment-label = Incremento
edit-field-identity-sequence-min-label = Valor mínimo
edit-field-identity-sequence-max-label = Valor máximo
edit-field-identity-sequence-cache-label = Tamanho do cache
edit-field-identity-sequence-cycle-label = Cycle
edit-table-editor-title = Tabela
edit-table-columns-heading = Colunas
edit-table-add-column = Adicionar coluna
edit-table-remove-column = Remover coluna
edit-editor-confirm = Confirmar
edit-editor-cancel = Cancelar
edit-delete-impact-title = Excluir
edit-delete-impact-dependents-heading = Estes objetos dependem do alvo e serão afetados por esta exclusão:
edit-delete-impact-external-heading = Referências externas (informativas):
edit-delete-impact-external-note = Referências de objetos fora do modelo são apenas listadas. Elas não impedem a exclusão.
edit-delete-confirm = Excluir
edit-delete-cancel = Cancelar
edit-entity-kind-schema = Schema
edit-entity-kind-table = Tabela
edit-entity-kind-column = Coluna
edit-entity-kind-constraint = Restrição
edit-entity-kind-index = Índice
edit-entity-kind-view = View
edit-entity-kind-materialized-view = View materializada
edit-entity-kind-function = Função
edit-entity-kind-procedure = Procedimento
edit-entity-kind-trigger = Trigger
edit-entity-kind-sequence = Sequência
edit-entity-kind-enum = Enum
edit-entity-kind-domain = Domínio
edit-entity-kind-composite = Tipo composto
edit-entity-kind-extension = Extensão
edit-entity-kind-partition = Partição
edit-entity-kind-rls-policy = Política RLS

error-edit-identifier-blank = O nome não pode ficar em branco.
error-edit-identifier-contains-nul = O nome não pode conter um byte NUL.
error-edit-identifier-too-long = O identificador tem { $len } bytes; identificadores do PostgreSQL têm no máximo { $max } bytes.
warning-edit-reserved-word = Este nome é uma palavra reservada do PostgreSQL e será colocado entre aspas.
error-edit-duplicate-name = O nome { $name } já é usado neste namespace.
error-edit-serial-and-generated = O tipo serial { $dataType } não pode ser combinado com generated ou identity.
error-edit-missing-referenced-table = A tabela referenciada { $qualifiedName } não está no modelo.
error-edit-missing-referenced-column = A coluna referenciada { $column } não está em { $qualifiedName }.
error-edit-missing-parent-column = A coluna { $column } não está na tabela pai.
error-edit-missing-reference = { $qualifiedName } não está no modelo.
error-edit-duplicate-entity-id = O id { $id } já é usado por outro objeto do projeto.
error-edit-external-reference-resolves = { $qualifiedName } está no modelo, então esta referência não pode ser marcada como externa.
error-edit-invalid-elsewhere = Esta alteração foi rejeitada porque deixaria algo fora deste editor apontando para o que foi alterado.
error-edit-duplicate-id-elsewhere = Esta alteração foi rejeitada porque daria a um objeto um id que outro objeto do projeto já usa.
error-edit-external-resolves-elsewhere = Esta alteração foi rejeitada porque deixaria uma referência marcada como externa apontando para um objeto que faz parte do projeto.
error-edit-apply-failed = A edição não pôde ser aplicada.
error-edit-unsupported-rename = Não é possível renomear: a entidade { $entity }, campo { $field }, contém uma expressão SQL ou tipo dependente que não pode ser atualizado com segurança.

edit-constraint-editor-title = Restrição
edit-index-editor-title = Índice
edit-field-constraint-kind-label = Tipo
edit-constraint-kind-primary-key = Chave primária
edit-constraint-kind-unique = Unique
edit-constraint-kind-foreign-key = Chave estrangeira
edit-constraint-kind-check = Check
edit-constraint-kind-exclusion = Exclusion
edit-constraint-columns-heading = Colunas
edit-constraint-include-heading = Include
edit-constraint-add-column = Adicionar coluna
edit-constraint-remove-column = Remover coluna
edit-constraint-add-include = Adicionar coluna include
edit-constraint-remove-include = Remover coluna include
edit-field-deferrable-label = Deferrable
edit-field-initially-deferred-label = Initially deferred
edit-field-nulls-not-distinct-label = Nulls not distinct
edit-field-referenced-table-label = Tabela referenciada
edit-field-referenced-external-label = Referência externa
edit-field-referenced-columns-heading = Colunas referenciadas
edit-constraint-add-referenced-column = Adicionar coluna referenciada
edit-constraint-remove-referenced-column = Remover coluna referenciada
edit-field-on-delete-label = On delete
edit-field-on-update-label = On update
edit-referential-no-action = No action
edit-referential-restrict = Restrict
edit-referential-cascade = Cascade
edit-referential-set-null = Set null
edit-referential-set-default = Set default
edit-field-on-delete-set-columns-heading = Colunas do on-delete set
edit-constraint-add-on-delete-set-column = Adicionar coluna set
edit-constraint-remove-on-delete-set-column = Remover coluna set
edit-field-match-type-label = Match
edit-match-simple = Simple
edit-match-full = Full
edit-match-partial = Partial
edit-field-not-valid-label = Not valid
edit-field-check-expression-label = Expressão check
edit-field-no-inherit-label = No inherit
edit-field-using-label = Using
edit-field-method-label = Método
edit-exclusion-elements-heading = Elementos
edit-constraint-add-element = Adicionar elemento
edit-constraint-remove-element = Remover elemento
edit-field-predicate-label = Predicado
edit-field-index-unique-label = Unique
edit-index-columns-heading = Colunas
edit-index-add-column = Adicionar coluna
edit-index-remove-column = Remover coluna
edit-index-include-heading = Include
edit-index-add-include = Adicionar coluna include
edit-index-remove-include = Remover coluna include
edit-field-element-target-label = Alvo
edit-element-target-column = Coluna
edit-element-target-expression = Expressão
edit-field-expression-label = Expressão
edit-field-operator-class-label = Classe de operador
edit-field-operator-class-parameters-label = Parâmetros da classe de operador
edit-field-sort-order-label = Ordem
edit-sort-order-default = Padrão
edit-sort-order-asc = Ascendente
edit-sort-order-desc = Descendente
edit-field-nulls-order-label = Ordem dos nulls
edit-nulls-order-default = Padrão
edit-nulls-order-first = First
edit-nulls-order-last = Last
edit-field-operator-label = Operador
edit-view-editor-title = View
edit-materialized-view-editor-title = View materializada
edit-function-editor-title = Função
edit-procedure-editor-title = Procedure
edit-trigger-editor-title = Trigger
edit-view-columns-heading = Colunas
edit-view-add-column = Adicionar coluna
edit-view-remove-column = Remover coluna
edit-field-check-option-label = Check option
edit-check-option-none = Nenhum
edit-check-option-cascaded = Cascaded
edit-check-option-local = Local
edit-field-security-barrier-label = Security barrier
edit-field-security-invoker-label = Security invoker
edit-field-populated-label = Populada
edit-view-dependencies-heading = Dependências
edit-view-add-dependency = Adicionar dependência
edit-view-remove-dependency = Remover dependência
edit-field-dependency-label = Dependência
edit-field-dependency-external-label = Referência externa
edit-matview-indexes-heading = Índices
edit-matview-add-index = Adicionar índice
edit-matview-remove-index = Remover índice
edit-function-arguments-heading = Argumentos
edit-function-add-argument = Adicionar argumento
edit-function-remove-argument = Remover argumento
edit-field-argument-mode-label = Modo
edit-argument-mode-in = In
edit-argument-mode-out = Out
edit-argument-mode-inout = In/out
edit-argument-mode-variadic = Variadic
edit-argument-mode-table = Table
edit-field-argument-default-label = Expressão padrão
edit-field-returns-set-label = Returns set
edit-field-language-label = Linguagem
edit-field-volatility-label = Volatilidade
edit-volatility-immutable = Immutable
edit-volatility-stable = Stable
edit-volatility-volatile = Volatile
edit-field-routine-security-label = Segurança
edit-routine-security-invoker = Invoker
edit-routine-security-definer = Definer
edit-field-strict-label = Strict
edit-field-parallel-safety-label = Parallel safety
edit-parallel-safe = Safe
edit-parallel-restricted = Restricted
edit-parallel-unsafe = Unsafe
edit-field-leakproof-label = Leakproof
edit-field-estimated-cost-label = Custo estimado
edit-field-estimated-rows-label = Linhas estimadas
edit-function-config-heading = Parâmetros de configuração
edit-function-add-config = Adicionar parâmetro
edit-function-remove-config = Remover parâmetro
edit-field-config-parameter-label = Parâmetro
edit-field-trigger-timing-label = Momento
edit-trigger-timing-before = Before
edit-trigger-timing-after = After
edit-trigger-timing-instead-of = Instead of
edit-field-trigger-events-heading = Eventos
edit-trigger-event-insert = Insert
edit-trigger-event-update = Update
edit-trigger-event-delete = Delete
edit-trigger-event-truncate = Truncate
edit-field-trigger-level-label = Nível
edit-trigger-level-row = Row
edit-trigger-level-statement = Statement
edit-field-trigger-function-label = Função
edit-field-trigger-function-external-label = Função externa
edit-trigger-arguments-heading = Argumentos
edit-trigger-add-argument = Adicionar argumento
edit-trigger-remove-argument = Remover argumento
edit-field-update-of-label = Update of columns
edit-trigger-update-of-columns-heading = Colunas do UPDATE OF
edit-trigger-add-update-of-column = Adicionar coluna
edit-trigger-remove-update-of-column = Remover coluna
edit-field-when-expression-label = Expressão WHEN
edit-field-old-transition-label = Tabela de transição OLD
edit-field-new-transition-label = Tabela de transição NEW
edit-field-trigger-enabled-label = Habilitado
edit-field-constraint-trigger-label = Constraint trigger
edit-field-constraint-table-label = Tabela da constraint
edit-field-constraint-table-external-label = Tabela da constraint externa
edit-schema-editor-title = Schema
edit-sequence-editor-title = Sequência
edit-enum-editor-title = Enum
edit-domain-editor-title = Domínio
edit-composite-editor-title = Tipo composto
edit-extension-editor-title = Extensão
edit-partition-editor-title = Partição
edit-rls-policy-editor-title = Política RLS
edit-enum-values-heading = Valores
edit-enum-add-value = Adicionar valor
edit-enum-remove-value = Remover valor
edit-field-enum-value-label = Rótulo
edit-field-owned-by-label = Owned by
edit-field-owned-by-external-label = Owner externo
edit-domain-checks-heading = Constraints check
edit-domain-add-check = Adicionar check
edit-domain-remove-check = Remover check
edit-composite-attributes-heading = Atributos
edit-composite-add-attribute = Adicionar atributo
edit-composite-remove-attribute = Remover atributo
edit-field-extension-version-label = Versão
edit-field-relocatable-label = Relocatable
edit-field-install-schema-label = Schema de instalação
edit-field-install-schema-external-label = Schema de instalação externo
edit-field-partition-strategy-label = Estratégia de partição
edit-partition-strategy-none = Nenhum
edit-partition-strategy-range = Range
edit-partition-strategy-list = List
edit-partition-strategy-hash = Hash
edit-partition-keys-heading = Chaves de partição
edit-partition-add-key = Adicionar chave
edit-partition-remove-key = Remover chave
edit-field-partition-key-label = Chave
edit-field-partition-of-label = Partição de
edit-field-partition-of-external-label = Tabela pai externa
edit-field-partition-bound-label = Bound da partição
edit-field-default-partition-label = Partição default
edit-field-permissive-label = Permissive
edit-field-policy-command-label = Comando
edit-policy-command-all = All
edit-policy-command-select = Select
edit-policy-command-insert = Insert
edit-policy-command-update = Update
edit-policy-command-delete = Delete
edit-rls-roles-heading = Papéis
edit-rls-add-role = Adicionar papel
edit-rls-remove-role = Remover papel
edit-field-role-label = Papel
edit-field-using-expression-label = Expressão USING
edit-field-with-check-expression-label = Expressão WITH CHECK

## edit-context-* / edit-need-schema-* — mirrors en.ftl's model-editing
## entry points (specs/model-editing/tasks.md task 22).

edit-context-edit = Editar
edit-context-delete = Excluir
edit-context-create-schema = Criar schema
edit-context-create-table = Criar tabela
edit-context-create-view = Criar view
edit-context-create-materialized-view = Criar materialized view
edit-context-create-function = Criar função
edit-context-create-procedure = Criar procedure
edit-context-create-sequence = Criar sequence
edit-context-create-enum = Criar enum
edit-context-create-domain = Criar domínio
edit-context-create-composite = Criar tipo composto
edit-context-create-extension = Criar extensão
edit-context-create-column = Criar coluna
edit-context-create-constraint = Criar constraint
edit-context-create-index = Criar índice
edit-context-create-trigger = Criar trigger
edit-context-create-partition = Criar partição
edit-context-create-rls-policy = Criar política RLS
edit-context-edit-constraint = Editar constraint
edit-context-delete-constraint = Excluir constraint
edit-context-edit-index = Editar índice
edit-context-delete-index = Excluir índice
edit-context-edit-trigger = Editar trigger
edit-context-delete-trigger = Excluir trigger
edit-context-edit-partition = Editar partição
edit-context-delete-partition = Excluir partição
edit-context-edit-rls-policy = Editar política RLS
edit-context-delete-rls-policy = Excluir política RLS
edit-context-edit-extension = Editar extensão
edit-context-delete-extension = Excluir extensão
edit-need-schema-title = Crie um schema primeiro
edit-need-schema-message = Este modelo não tem schema. Crie um schema antes de adicionar outros objetos.
edit-need-schema-confirm = Criar schema
edit-locked-import = A edição fica bloqueada enquanto uma importação está em andamento.
edit-editor-target-missing-title = A entidade não existe mais
edit-editor-target-missing-message = A entidade em edição não está mais no modelo. Alterações não confirmadas foram descartadas.
