#!/usr/bin/env perl
# Fails when user-facing text uses a word that GLOSSARY.md says to avoid.
#
# The words come from the "_Avoid_:" lines of GLOSSARY.md, so the glossary
# is the only list. scripts/glossary-allowances.txt names the phrases in
# which an avoided word is right, and the avoided words this cannot judge.
# A line with a "glossary-ok: <why>" comment is not checked.
#
# User-facing text is: in templates/ and extension/*.html, the text of the
# page and the title, aria-label, placeholder, alt and value attributes; in
# src/ and extension/*.js, a string that has a space in it or starts with
# a capital letter, which leaves out field names, paths and SQL names.
#
#   scripts/check-glossary.pl           check the tree
#   scripts/check-glossary.pl --words   list what is checked and what is not
use strict;
use warnings;
use File::Basename qw(dirname);
use File::Find qw(find);

$| = 1;

chdir dirname(__FILE__) . '/..' or die "cannot enter the repository: $!\n";

# What GLOSSARY.md avoids: word => the terms to say instead.
my (%avoided, $term);
for (read_lines('GLOSSARY.md')) {
    if (/^\*\*(.+?)\*\*:/) {
        $term = $1;
    } elsif (/^_Avoid_:\s*(.+?)\s*$/) {
        push @{ $avoided{ lc $_ } }, $term for split /\s*,\s*/, $1;
    }
}
die "GLOSSARY.md has no _Avoid_ lines\n" unless %avoided;

my (@allowed, %unchecked);
my $allowances = 'scripts/glossary-allowances.txt';
for (read_lines($allowances)) {
    next if /^\s*(#|$)/;
    if (/^allow:\s*(.+?)\s*$/) {
        push @allowed, lc $1;
    } elsif (/^unchecked:\s*(.+?)\s*$/) {
        die "$allowances: GLOSSARY.md does not avoid \"$1\"\n" unless $avoided{ lc $1 };
        $unchecked{ lc $1 } = 1;
    } else {
        die "$allowances: cannot read the line: $_";
    }
}
# Longest first, so that "costco member" is found before "member" could be.
my @checked = sort { length $b <=> length $a || $a cmp $b } grep { !$unchecked{$_} } keys %avoided;

if (@ARGV && $ARGV[0] eq '--words') {
    print "checked: $_ (say ", join(' or ', @{ $avoided{$_} }), ")\n" for sort @checked;
    print "unchecked: $_\n" for sort keys %unchecked;
    print "allowed: $_\n" for sort @allowed;
    exit 0;
}

# A word also matches its plural.
sub pattern {
    my ($word) = @_;
    my $plural = $word =~ /y$/ ? quotemeta(substr $word, 0, -1) . '(?:y|ies)' : quotemeta($word) . '(?:e?s)?';
    return qr/(?<![\w-])$plural(?![\w-])/;
}
my %pattern = map { $_ => pattern($_) } @checked;
my $allowed = @allowed ? join '|', map { quotemeta } sort { length $b <=> length $a } @allowed : '(?!)';

my @files;
find(
    {
        no_chdir => 1,
        wanted   => sub {
            $File::Find::prune = 1 if m{/(node_modules|test)$};
            push @files, $_ if -f && /\.(rs|html|js)$/;
        },
    },
    'src', 'templates', 'extension'
);

my $found = 0;
for my $file (sort @files) {
    my $source = join '', read_lines($file);
    my @texts = $file =~ /\.html$/ ? page_text($source) : strings($source, $file =~ /\.rs$/);
    my @lines = split /\n/, $source;
    for my $text (@texts) {
        my ($line, $said) = @$text;
        next if $lines[$line - 1] =~ /glossary-ok:/;
        my $plain = lc $said;
        $plain =~ s/($allowed)/' ' x length $1/ge;
        for my $word (@checked) {
            next unless $plain =~ $pattern{$word};
            $said =~ s/\s+/ /g;
            $said =~ s/^ | $//g;
            print "$file:$line: \"$word\" (say ", join(' or ', @{ $avoided{$word} }), "): $said\n";
            $found++;
        }
    }
}
if ($found) {
    print STDERR "$found uses of words that GLOSSARY.md avoids. Use the glossary's term, or if the\n",
        "word is right here, add the phrase to $allowances or end the line with a\n",
        "\"glossary-ok: <why>\" comment.\n";
    exit 1;
}
print "No avoided words in user-facing text (", scalar @checked, " words checked, ", scalar @files, " files)\n";

sub read_lines {
    my ($path) = @_;
    open my $in, '<:encoding(UTF-8)', $path or die "cannot read $path: $!\n";
    return <$in>;
}

# Replaces everything but the line ends with spaces, so that what is left
# stays on its line.
sub blank {
    my ($text) = @_;
    $text =~ s/[^\n]/ /g;
    return $text;
}

# The text a person reads on a page, line by line.
sub page_text {
    my ($page) = @_;
    $page =~ s/(\{#.*?#\}|\{%.*?%\}|\{\{.*?\}\}|<!--.*?-->)/blank($1)/gse;
    $page =~ s/(<(script|style)\b.*?<\/\2>)/blank($1)/gsie;
    $page =~ s/(<[^>]*>)/shown_attributes($1)/gse;
    my ($number, @texts) = (0);
    for (split /\n/, $page) {
        $number++;
        push @texts, [$number, $_] if /\S/;
    }
    return @texts;
}

# A tag with only the attributes a person reads left in it.
sub shown_attributes {
    my ($tag) = @_;
    my $shown = blank($tag);
    while ($tag =~ /\b(?:title|aria-label|placeholder|alt|value)\s*=\s*"([^"]*)"/g) {
        substr($shown, $-[1], length $1) = $1;
    }
    return $shown;
}

# The strings of a Rust or JavaScript file that read as text for a person.
sub strings {
    my ($source, $rust) = @_;
    # In Rust a single quote starts a character or a lifetime, not a string.
    my $quoted = $rust ? qr/'(?:[^'\\\n]|\\[^'\n]+)'/ : qr/'(?<text>(?:[^'\\\n]|\\.)*)'/;
    my @texts;
    while (
        $source =~ m{
            //[^\n]* | /\*.*?\*/                    # comments
          | r(\#*)"(?<text>.*?)"\g1                  # Rust raw strings
          | "(?<text>(?:[^"\\]|\\.)*)"
          | $quoted
          | `(?<text>(?:[^`\\]|\\.)*)`
        }gsx
        )
    {
        my ($text, $start) = ($+{text}, $-[0]);
        next unless defined $text && $text =~ /[a-z]/;
        next unless $text =~ /\s/ || $text =~ /^[A-Z]/;
        my $line = 1 + (substr($source, 0, $start) =~ tr/\n//);
        $text =~ s/\\n|\\\n\s*/ /g;
        $text =~ s/\\(.)/$1/g;
        push @texts, [$line, $text];
    }
    return @texts;
}
