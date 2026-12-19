var zyCGI = "/cgi-bin/zysh-cgi?filter=js2";
var zyCGI_P = "/cgi-bin/zysh-cgi";

function retrieveData(scope, showCmd, callback, id) {
    var length = showCmd.length;
    var cli = composeMultiCLI(showCmd);
    issueCLI(cli, scope, showCmd, length, callback, id);
}

/* issue CLI and set Store to record data return */
function issueCLI(cli, scope, cmd, len, cb, id) {
    Ext.Ajax.request({
        url: zyCGI_P,
        method: 'POST',
        params: { filter:'js2', cmd:cli, write:0 },

function composeCLI(CLIs){
    if(CLIs.length == 0) {Ext.log('### CLI is empty. '); return ''};
    if(cliLog){
        Ext.log('### CLI Start ');
        Ext.each(CLIs, function(r, i) {
            Ext.log('['+i+'] '+r);
        });
        Ext.log('### CLI End ')
    };
    return CLIs;
}
