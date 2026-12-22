#include "nixklaw/src/main.rs.h"
#include "shim.hh"
#include "parser-scanner-decls.hh"
#include "nix/expr/eval.hh"
#include "nix/expr/eval-gc.hh"
#include "nix/expr/eval-inline.hh"
#include "nix/expr/eval-settings.hh"
#include "nix/expr/print.hh"
#include "nix/fetchers/fetch-settings.hh"
#include "nix/store/globals.hh"
#include "nix/store/store-open.hh"
#include "nix/util/terminal.hh"
#include <chrono>
#include <sstream>

using namespace nix;

//VC: defined by the flex output inside libnixexpr
YY_DECL;

static bool read_only = true;
static fetchers::Settings * fetch_settings;
static EvalSettings * eval_settings;
static std::shared_ptr<EvalState> * state;

void nix_init()
{
    initLibStore(false);
    initGC();
    fetch_settings = new fetchers::Settings{};
    eval_settings = new EvalSettings{read_only};
    eval_settings->nixPath = {};
    state = new std::shared_ptr<EvalState>(
        std::allocate_shared<EvalState>(traceable_allocator<EvalState>(), LookupPath{}, openStore("dummy://"), *fetch_settings, *eval_settings, nullptr));
}

//VC: enable or disable the only experimental feature the lexer looks at
static void set_pipe_operators(bool enabled)
{
    static int current = -1;
    if (current == int(enabled))
        return;
    current = enabled;
    experimentalFeatureSettings.experimentalFeatures.override(
        enabled ? std::set<ExperimentalFeature>{Xp::PipeOperators} : std::set<ExperimentalFeature>{});
}

//VC: a scanner over a private copy of the source, set up exactly as parseExprFromBuf does
struct Scan
{
    std::string buffer;
    PosTable positions;
    DocCommentMap documentation;
    LexerState lexer_state;
    ParserState parser_state;
    yyscan_t scanner;

    Scan(std::string_view source, bool repl_bindings)
        : buffer(source)
        , lexer_state{
              .positionToDocComment = documentation,
              .positions = positions,
              .origin = positions.addOrigin(Pos::String{.source = make_ref<std::string>(source)}, source.size() + 2),
          }
        , parser_state{
              .lexerState = lexer_state,
              .exprs = (*state)->mem.exprs,
              .symbols = (*state)->symbols,
              .positions = positions,
              .result = nullptr,
              .basePath = (*state)->rootPath(CanonPath::root),
              .origin = lexer_state.origin,
              .rootFS = (*state)->rootFS,
              .settings = *eval_settings,
          }
    {
        buffer.append("\0\0", 2);
        yylex_init_extra(&lexer_state, &scanner);
        yy_scan_buffer(buffer.data(), buffer.size(), scanner);
        if (repl_bindings)
            setReplBindingsMode(scanner);
    }

    ~Scan()
    {
        yylex_destroy(scanner);
    }
};

//VC: a token number seen from Rust: a kind, plus the spelling for tokens that have exactly one
struct NamedToken
{
    Kind kind;
    std::string_view spelling;
};

//VC: flex token numbers to names the oracle can use without seeing parser-tab.hh
static NamedToken name_of(int token)
{
    using enum nix::Parser::token::token_kind_type;
    switch (token) {
    case ID: return {Kind::Identifier};
    case STR: return {Kind::Text};
    case IND_STR: return {Kind::IndentedText};
    case INT_LIT: return {Kind::Integer};
    case FLOAT_LIT: return {Kind::Float};
    case PATH: return {Kind::Path};
    case HPATH: return {Kind::HomePath};
    case SPATH: return {Kind::LookupPath};
    case PATH_END: return {Kind::PathEnd};
    case URI: return {Kind::Uri};
    case DOLLAR_CURLY: return {Kind::InterpolationOpen};
    case IND_STRING_OPEN: return {Kind::IndentedOpen};
    case IND_STRING_CLOSE: return {Kind::IndentedClose};
    case REPL_BINDINGS: return {Kind::ReplBindings};
    case IF: return {Kind::Keyword, "if"};
    case THEN: return {Kind::Keyword, "then"};
    case ELSE: return {Kind::Keyword, "else"};
    case ASSERT: return {Kind::Keyword, "assert"};
    case WITH: return {Kind::Keyword, "with"};
    case LET: return {Kind::Keyword, "let"};
    case IN_KW: return {Kind::Keyword, "in"};
    case REC: return {Kind::Keyword, "rec"};
    case INHERIT: return {Kind::Keyword, "inherit"};
    case OR_KW: return {Kind::Keyword, "or"};
    case EQ: return {Kind::Operator, "=="};
    case NEQ: return {Kind::Operator, "!="};
    case LEQ: return {Kind::Operator, "<="};
    case GEQ: return {Kind::Operator, ">="};
    case UPDATE: return {Kind::Operator, "//"};
    case CONCAT: return {Kind::Operator, "++"};
    case AND: return {Kind::Operator, "&&"};
    case OR: return {Kind::Operator, "||"};
    case IMPL: return {Kind::Operator, "->"};
    case PIPE_FROM: return {Kind::Operator, "<|"};
    case PIPE_INTO: return {Kind::Operator, "|>"};
    case ELLIPSIS: return {Kind::Operator, "..."};
    default: return {token < 256 ? Kind::Character : Kind::Unknown};
    }
}

//VC: the semantic value of a token as bytes, so that Rust compares contents and not pointers
static rust::Vec<uint8_t> text_of(std::string_view text)
{
    rust::Vec<uint8_t> result;
    result.reserve(text.size());
    for (char c : text)
        result.push_back(uint8_t(c));
    return result;
}

LexResult lex(rust::Slice<const uint8_t> source, bool repl_bindings, bool pipe_operators)
{
    set_pipe_operators(pipe_operators);
    Scan scan({reinterpret_cast<const char *>(source.data()), source.size()}, repl_bindings);
    LexResult result{};
    result.error_line = 0;
    result.error_column = 0;
    Parser::value_type value;
    Parser::location_type location{};
    try {
        while (true) {
            int token = yylex(&value, &location, scan.scanner, &scan.parser_state);
            if (token <= 0)
                break;
            Token entry{};
            auto named = name_of(token);
            entry.kind = named.kind;
            entry.begin = location.beginOffset;
            entry.end = location.endOffset;
            switch (entry.kind) {
            case Kind::Identifier: case Kind::Text: case Kind::IndentedText: case Kind::Path: case Kind::HomePath:
            case Kind::LookupPath: case Kind::Uri:
                entry.text = text_of(value.as<StringToken>());
                break;
            case Kind::Integer:
                entry.integer = value.as<NixInt>().value;
                break;
            case Kind::Float:
                entry.float_bits = std::bit_cast<uint64_t>(value.as<NixFloat>());
                break;
            case Kind::Character:
                entry.text.push_back(uint8_t(token));
                break;
            default:
                entry.text = text_of(named.spelling);
                break;
            }
            result.tokens.push_back(std::move(entry));
        }
    } catch (BaseError & error) {
        result.error = filterANSIEscapes(error.info().msg.str(), true);
        if (error.info().pos) {
            result.error_line = error.info().pos->line;
            result.error_column = error.info().pos->column;
        }
    }
    result.final_offset = location.endOffset;
    for (auto & [position, comment] : scan.documentation) {
        auto offset_of = [&](PosIdx index) { return int32_t(scan.lexer_state.origin.offsetOf(index)); };
        result.documentation.push_back({offset_of(position), offset_of(comment.begin), offset_of(comment.end)});
    }
    return result;
}

rust::String evaluate(rust::Str source)
{
    auto & s = **state;
    try {
        auto * e = s.parseExprFromString(std::string(source), s.rootPath(CanonPath::root));
        auto * v = s.allocValue();
        s.eval(e, *v);
        s.forceValueDeep(*v);
        std::ostringstream out;
        printValue(s, out, *v, PrintOptions{.force = true, .derivationPaths = false});
        return out.str();
    } catch (BaseError & error) {
        //VC: only the message, without colours or traces, so results compare cleanly
        throw std::runtime_error(filterANSIEscapes(error.info().msg.str(), true));
    }
}

uint64_t lex_count(rust::Slice<const uint8_t> source, bool pipe_operators)
{
    set_pipe_operators(pipe_operators);
    Scan scan({reinterpret_cast<const char *>(source.data()), source.size()}, false);
    Parser::value_type value;
    Parser::location_type location{};
    uint64_t count = 0;
    while (yylex(&value, &location, scan.scanner, &scan.parser_state) > 0)
        count++;
    return count;
}

double lex_benchmark(rust::Slice<const uint8_t> source, uint32_t passes, bool pipe_operators)
{
    set_pipe_operators(pipe_operators);
    double best = 1e300;
    for (uint32_t pass = 0; pass < passes; pass++) {
        Scan scan({reinterpret_cast<const char *>(source.data()), source.size()}, false);
        Parser::value_type value;
        Parser::location_type location{};
        auto start = std::chrono::steady_clock::now();
        while (yylex(&value, &location, scan.scanner, &scan.parser_state) > 0)
            ;
        std::chrono::duration<double, std::nano> elapsed = std::chrono::steady_clock::now() - start;
        best = std::min(best, elapsed.count());
    }
    return best;
}

rust::String position_table_wrap()
{
    PosTable table;
    std::ostringstream out;
    for (std::string name : {"first", "second", "third", "fourth"}) {
        size_t size = name == "first" || name == "second" ? size_t(3) << 30 : 100;
        auto origin = table.addOrigin(Pos::String{.source = make_ref<std::string>(name)}, size);
        auto resolved = table.originOf(table.add(origin, 0));
        auto text = std::get_if<Pos::String>(&resolved);
        out << name << " resolves to " << (text ? *text->source : "nothing") << "; ";
    }
    return out.str();
}
