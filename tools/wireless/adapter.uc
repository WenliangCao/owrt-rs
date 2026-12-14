global.commands=[];
global.files={};
global.calls=[];
global.run_command=function(cmd) {
    push(global.commands,cmd);
    return ("wpa_supplicant -vmesh" == cmd && !global.case_data.mesh) ? 1 : 0;
};
global.ubus={
    list:function(){return true;},
    call:function(service,method,args){
        push(global.calls,[service,method,args]);
        if (service=='network.wireless' && method=='status')
            return {radio0:{config:{country:global.case_data.country}}};
        return {pid:(service=='hostapd')?111:222};
    }
};
